using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private List<Node> RailCommands(IReadOnlyList<ConversationEntry> entries, int capacity, out string summary)
    {
        var background = ToolItems(SessionStatus?["background_tasks"]).Reverse()
            .Where(status => status["task"] != null && Field(status["task"], "kind") != "agent").ToList();
        var backgroundIds = background.Select(row => Field(row["task"], "item_id")).Where(id => id.Length > 0).ToHashSet();
        int current = entries.Count == 0 ? -1 : entries[^1].Turn;
        var running = new List<ConversationEntry>();
        var finished = new List<ConversationEntry>();
        int failed = 0;
        for (int i = entries.Count - 1; i >= 0 && entries[i].Turn == current; --i)
        {
            var entry = entries[i];
            if (entry.Kind != "command_execution" || backgroundIds.Contains(entry.ItemId)) continue;
            string status = Field(entry.Data, "status");
            if (status == "in_progress") running.Add(entry);
            else finished.Add(entry);
            if (status == "failed") failed++;
        }

        string Count(string key, int count) => L("rail." + key).Replace("%{count}", count.ToString());
        var labels = new List<string>();
        int total = running.Count + finished.Count;
        int active = background.Count(row => !Flag(row, "ended"));
        if (total > 0) labels.Add(running.Count > 0 ? Count("commands_running", running.Count) :
            Count(total == 1 ? "commands_one" : "commands", total));
        if (active > 0) labels.Add(Count("commands_background", active));
        if (failed > 0) labels.Add(Count("commands_failed", failed));
        summary = string.Join(" · ", labels);

        int count = total + background.Count;
        if (count == 0) return [];
        int limit = count > capacity ? Math.Max(1, capacity - 1) : count;
        var rows = Column().AlignItems(Align.Stretch).Gap(3).TestId("rail-command-list");
        foreach (var status in background.Take(limit))
        {
            var task = status["task"];
            string id = Field(task, "item_id");
            var original = id.Length == 0 ? null : entries.LastOrDefault(e =>
                e.Kind == "command_execution" && e.ItemId == id);
            string name = original == null ? Field(task, "name") : Field(original.Data, "command");
            bool ended = Flag(status, "ended");
            var row = Row(Design.Icon(ended ? "circle-check" : "terminal", 13),
                Text(name.Replace('\n', ' ')).Font(Design.Mono).FontSize(12).LineHeight(16).MaxLines(1).Grow())
                .Gap(5).AlignItems(Align.Center).Padding(2, 3).ToolTip(name)
                .TestId("rail-background-" + Field(task, "id"));
            if (id.Length > 0) row.Clickable(() => JumpToRailItem(id)).AccessibleName(name);
            if (!ended) row.Add(BackgroundAction(status, true));
            rows.Add(row);
        }
        foreach (var entry in running.Concat(finished).Take(limit - background.Count))
        {
            string status = Field(entry.Data, "status");
            var icon = status switch
            {
                "in_progress" => Design.Icon("circle-dot", 13).Foreground(Design.Warning),
                "failed" => Design.Icon("circle-x", 13).Foreground(Design.Negative),
                "declined" or "interrupted" => Design.Icon("ban", 13).Foreground(Design.Muted),
                _ => Design.Icon("circle-check", 13).Foreground(Design.Positive)
            };
            string command = Field(entry.Data, "command");
            var row = Row(Text(command.Replace('\n', ' ')).Font(Design.Mono).MaxLines(1).FontSize(12).LineHeight(16).Grow())
                .Gap(8).AlignItems(Align.Center).Padding(4, 4).ToolTip(command).Clickable(() => JumpToRailItem(entry.ItemId))
                .AccessibleName(command).TestId("rail-command-" + entry.ItemId);
            if (Field(entry.Data, "exit_code") is { Length: > 0 } code && code != "0")
                row.Add(Text(code).Font(Design.Mono).Color(Design.Muted).FontSize(12));
            row.Add(icon);
            rows.Add(row);
        }
        if (count > limit) rows.Add(Text(Count("commands_more", count - limit))
            .FontSize(12).LineHeight(16).Padding(4, 2).Color(Design.Muted).TestId("rail-commands-more"));
        return [rows];
    }

    private void JumpToRailItem(string id)
    {
        if (id.Length == 0) return;
        if (conversationLog.ItemKey(id) is { } key)
        {
            if (visibleEntryKeys.TryGetValue(key, out var group)) Expansion(group).Value = true;
            Expansion(key).Value = true;
        }
        messageHit = new(SessionId, id);
        window.Post(RevealMessageHit);
    }

    private List<Node> RailThread()
    {
        var rows = new List<Node>();
        if (SessionMeta?["fork_origin"] is { } origin)
        {
            string id = ToolString(origin, "thread_id");
            var source = ThreadMeta(id);
            string name = (string?)source?["title"] ?? ToolString(origin, "title");
            var row = Row(Design.Icon("git-branch", 14), Text(L("fork.forked_from").Replace("%{title}", name)).MaxLines(1).FontSize(13))
                .AlignItems(Align.Center).Gap(5).Padding(2, 3);
            if (source != null) row.Clickable(() => SelectSession(id));
            rows.Add(row);
        }
        foreach (var id in ToolItems(SessionMeta?["control_watches"]).SelectMany(w => ToolItems(w["thread_ids"])).Select(v => v.ToString()).Distinct())
        {
            var target = ThreadMeta(id);
            string name = (string?)target?["title"] ?? id;
            var line = Row(Design.Icon("eye", 14), Text(L("chat.rail_watching").Replace("%{title}", name)).MaxLines(1).FontSize(13).Grow())
                .AlignItems(Align.Center).Gap(5).Padding(2, 3);
            if (target != null) line.Clickable(() => SelectSession(id));
            if (!ViewOnly) line.Add(Design.IconButton("eye-off", L("chat.rail_stop_watching"),
                () => Command("stop_watching_threads", new() { ["session_id"] = SessionId, ["thread_ids"] = new JsonArray(id) }), 12, 20));
            rows.Add(line);
        }
        return rows;
    }

    private sealed record RailShot(string Item, int Index, long? Timestamp);
    private (string Session, string Item, int Index)? selectedRailShot;
    private (string Session, string Item, int Index)? requestedRailShot;
    private readonly Signal<ImageSource?> railShotSource = new(null);

    private List<Node> RailScreens(IReadOnlyList<ConversationEntry> entries)
    {
        var shots = new List<RailShot>();
        foreach (var entry in entries)
        {
            if (entry.Kind != "tool_call" || entry.ItemId.Length == 0 || entry.Data["image_reads"] is not JsonArray images) continue;
            string name = ToolString(entry.Data, "name").Replace("mcp__", "").Replace("__", "/");
            if (name != "tcode_computer_use/observe_ui" && !(name == "observe_ui" && ToolString(entry.Data, "server") == "tcode_computer_use")) continue;
            long? when = entry.Position >= 0 && entry.Position < Records.Count ? (long?)Records[entry.Position]["ts"] : null;
            for (int i = 0; i < images.Count; i++) shots.Add(new(entry.ItemId, i, when));
        }
        if (shots.Count == 0) return [];
        string session = SessionId;
        int at = shots.FindIndex(s => selectedRailShot == (session, s.Item, s.Index));
        if (at < 0) at = shots.Count - 1;
        var shot = shots[at];
        var key = (session, shot.Item, shot.Index);
        if (Online && requestedRailShot != key)
        {
            requestedRailShot = key;
            railShotSource.Value = null;
            // Session events can rebuild the rail while its thumbnail is loading.
            // Keep the host request on the window instead of the transient card.
            window.Post(() =>
            {
                if (!Unmounted.IsCancellationRequested && requestedRailShot == key) _ = Load();
            });
        }
        var preview = Dynamic(() => railShotSource.Value is { } image
            ? Image(image).Stretch(Stretch.Uniform).AspectRatio(16f / 10).Background(Design.MutedSurface)
                .CornerRadius(10).Clip().AccessibleName(L("chat.rail_screen"))
                .Clickable(() => OpenImage(L("chat.rail_screen"), image, OriginalItem(session, shot.Item, shot.Index)))
            : Stack().AspectRatio(16f / 10).Background(Design.MutedSurface).CornerRadius(10));
        var bar = Row().AlignItems(Align.Center).Gap(4);
        bar.Add(Spacer().Grow());
        if (shot.Timestamp is { } ts) bar.Add(Text(ThreadAge(ts / 1000)).FontSize(12).LineHeight(16).Color(Design.Muted));
        if (shots.Count > 1)
        {
            bar.Add(Design.IconButton("chevron-left", L("preview.back"), () => Step(-1), 12, 20).Enabled(at > 0));
            bar.Add(Text($"{at + 1}/{shots.Count}").FontSize(12).LineHeight(16));
            bar.Add(Design.IconButton("chevron-right", L("preview.forward"), () => Step(1), 12, 20).Enabled(at < shots.Count - 1));
        }
        return [preview, bar];

        void Step(int direction)
        {
            var next = shots[Math.Clamp(at + direction, 0, shots.Count - 1)];
            selectedRailShot = (session, next.Item, next.Index);
            Refresh();
        }
        JsonObject Fields() => new() { ["session_id"] = session, ["item_id"] = shot.Item, ["image_index"] = shot.Index };
        async Task Load()
        {
            var args = Fields();
            args["width"] = 544;
            args["height"] = 320;
            var image = await Query("read_item_image_preview", args).ConfigureAwait(false);
            if (image?["content"] is not JsonValue encoded) return;
            byte[] bytes = Convert.FromBase64String(encoded.ToString());
            window.Post(() =>
            {
                if (!Unmounted.IsCancellationRequested && SessionId == session && requestedRailShot == key)
                    railShotSource.Value = ImageSource.FromBytes(bytes);
            });
        }
    }
}
