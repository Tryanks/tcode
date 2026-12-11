using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private List<Node> RailCommands(IReadOnlyList<ConversationEntry> entries, out string summary)
    {
        var rows = new List<Node>();
        var backgroundIds = new HashSet<string>();
        int running = 0, failed = 0, background = 0, total = 0;
        foreach (var status in ToolItems(SessionStatus?["background_tasks"]).Reverse())
        {
            var task = status["task"];
            if (task == null || ToolString(task, "kind") == "agent") continue;
            string id = ToolString(task, "item_id"), name = ToolString(task, "name");
            if (id.Length > 0) backgroundIds.Add(id);
            bool ended = ToolBool(status, "ended");
            if (!ended) background++;
            var row = Row(Design.Icon(ended ? "circle-check" : "terminal", 13), Text(name).Font(Design.Mono).FontSize(12).MaxLines(1).Grow())
                .Gap(5).AlignItems(Align.Center).Padding(2, 3);
            if (id.Length > 0) row.Clickable(() => JumpToRailItem(id));
            if (!ended && !ViewOnly && ToolString(SessionStatus?["background_control"], "stop") is "each" or "each_and_all")
                row.Add(Design.IconButton("square", L("background.stop_task"), () => _ = StopRailTask(), 12, 20));
            rows.Add(row);
            async Task StopRailTask()
            {
                string session = SessionId;
                if (await SettingsDialog(L("background.stop_confirm_title_one"), close => Column(Text(name).Wrap(),
                        Row(SubtleButton(L("settings.cancel"), () => close(false)), Button(L("background.stop_confirm"), () => close(true))).Justify(Justify.End))) &&
                    session == SessionId && !ViewOnly)
                    Command("stop_background_task", new() { ["session_id"] = session, ["task_id"] = ToolString(task, "id") });
            }
        }
        int turnStart = 0;
        for (int i = Records.Count - 1; i >= 0; i--)
            if (ToolString(Records[i]["event"], "type") == "turn_started") { turnStart = i; break; }
        foreach (var entry in entries.Reverse())
        {
            if (entry.Position < turnStart || entry.Kind != "command_execution" || backgroundIds.Contains(entry.ItemId)) continue;
            string mark = ToolString(entry.Data, "status"), command = ToolString(entry.Data, "command");
            if (mark == "in_progress") running++;
            if (mark == "failed") failed++;
            total++;
            var icon = Design.Icon(mark switch { "in_progress" => "circle-dot", "failed" => "circle-x", _ => "circle-check" }, 13)
                .Foreground(mark switch { "in_progress" => Design.Warning, "failed" => Design.Negative, _ => Design.Positive });
            rows.Add(Row(Text(command.Replace('\n', ' ')).Font(Design.Mono).MaxLines(1).FontSize(12).Grow(), icon)
                .Gap(5).AlignItems(Align.Center).Padding(2, 3).ToolTip(command).Clickable(() => JumpToRailItem(entry.ItemId)));
        }
        string Count(string key, int count) => L("rail." + key).Replace("%{count}", count.ToString());
        var labels = new List<string>();
        if (total > 0) labels.Add(running > 0 ? Count("commands_running", running) : Count(total == 1 ? "commands_one" : "commands", total));
        if (background > 0) labels.Add(Count("commands_background", background));
        if (failed > 0) labels.Add(Count("commands_failed", failed));
        summary = string.Join(" · ", labels);
        return rows;
    }

    private void JumpToRailItem(string id)
    {
        if (id.Length == 0) return;
        messageHit = (SessionId, id);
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
            ? Image(image).Height(126).AccessibleName(L("chat.rail_screen")).Clickable(() => _ = Full())
            : Stack().Height(126));
        var bar = Row().AlignItems(Align.Center).Gap(4);
        if (shot.Timestamp is { } ts) bar.Add(Text(ThreadAge(ts / 1000)).FontSize(12).Color(Design.Muted).Grow());
        if (shots.Count > 1)
        {
            bar.Add(Design.IconButton("chevron-left", L("preview.back"), () => Step(-1), 12, 20).Enabled(at > 0));
            bar.Add(Text($"{at + 1}/{shots.Count}").FontSize(12));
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
        async Task Full()
        {
            var image = await Query("read_item_image", Fields());
            if (session != SessionId || image?["content"] is not JsonValue encoded) return;
            var original = ImageSource.FromBytes(Convert.FromBase64String(encoded.ToString()));
            await SettingsDialog(L("chat.rail_screen"), _ => Image(original).MaxHeight(window.Size.Height * .7f), wide: true);
        }
    }
}
