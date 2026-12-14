using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private bool BackgroundOperable => !ViewOnly && !Flag(SessionStatus, "conversation_read_only");
    private string BackgroundStopMode => Field(SessionStatus?["background_control"], "stop");

    private bool Stoppable(JsonNode status) =>
        BackgroundOperable && BackgroundStopMode is "each" or "each_and_all" &&
        Flag(status, "listed") && !Flag(status, "ended") && status["stopping_since"] == null;

    private Node BackgroundAction(JsonNode task, bool compact)
    {
        string host = HostId, session = SessionId, id = Field(task["task"], "id");
        if (Flag(task, "ended")) return Text(L("background.ended")).FontSize(12).Color(Design.Muted);
        if (task["stopping_since"] != null)
        {
            Node Waiting() => Row(ProgressRing().Width(12).Height(12),
                Text(L("background.stopping")).FontSize(12).Color(Design.Muted)).Gap(4).AlignItems(Align.Center);
            if (BackgroundOperable && messageDrafts.TryGetValue((host, session), out var draft) &&
                draft.Stops.Find(id) is { } stop)
                return Show(() => stop.Due.Value, () => ForceTermination(stop), Waiting);
            return Waiting();
        }
        if (!Stoppable(task)) return Row();
        void Stop()
        {
            if (host != HostId || session != SessionId || !Elements(SessionStatus?["background_tasks"])
                .Any(row => Field(row["task"], "id") == id && Stoppable(row))) return;
            Command("stop_background_task", new() { ["session_id"] = session, ["task_id"] = id });
        }
        Node button = compact
            ? Design.IconButton("square", L("background.stop_task"), Stop, 12, 24)
            : SubtleButton(L("background.stop"), Stop).ToolTip(L("background.stop_task"));
        return button.TestId("background-stop-" + id);
    }

    private Node BackgroundActivityRows()
    {
        var rows = Column().Gap(4).AlignItems(Align.Stretch);
        var tasks = Elements(SessionStatus?["background_tasks"]).ToArray();
        var active = tasks.Where(task => !Flag(task, "ended")).ToArray();
        var stoppable = tasks.Where(Stoppable).ToArray();
        string harness = HarnessName(SessionStatus);
        if (active.Length > 0)
            rows.Add(Text(L("background.running").Replace("%{harness}", harness).Replace("%{count}", active.Length.ToString()))
                .FontSize(13).Color(Design.Muted));
        foreach (var task in tasks)
        {
            string name = Field(task["task"], "name");
            var title = Text(name).Wrap().Grow().MinWidth(0);
            if (!Flag(task["task"], "started_reported"))
                title.ToolTip(L("background.first_seen").Replace("%{harness}", harness));
            rows.Add(Row(title, BackgroundAction(task, false)).AlignItems(Align.Center).Gap(6));
        }
        if (stoppable.Length > 0)
        {
            var host = HostId;
            var session = SessionId;
            rows.Add(Button(L("background.stop_all"), () => _ = StopBackground(host, session, stoppable))
                .AlignSelf(Align.End).TestId("background-stop-all"));
        }
        else if (active.Length > 0 && BackgroundStopMode is "" or "none")
            rows.Add(Text(L("background.no_stop").Replace("%{harness}", harness)).Wrap().Color(Design.Muted).FontSize(13));
        return rows;
    }

    private async Task StopBackground(string host, string session, JsonNode[] tasks)
    {
        var title = tasks.Length == 1 ? L("background.stop_confirm_title_one") :
            L("background.stop_confirm_title").Replace("%{count}", tasks.Length.ToString());
        var names = tasks.Select(row => Field(row["task"], "name").ReplaceLineEndings(" "));
        var body = L("background.stop_confirm_description").Replace("%{names}", string.Join("\n", names));
        if (await Dialog.Show(title, body, L("background.stop_confirm"), close: L("settings.cancel"))
            != ContentDialogResult.Primary || HostId != host || session != SessionId || !BackgroundOperable) return;
        var accepted = tasks.Select(row => Field(row["task"], "id")).ToHashSet();
        var current = Elements(SessionStatus?["background_tasks"]).Where(Stoppable)
            .Select(row => Field(row["task"], "id")).ToArray();
        if (current.Length == 0) return;
        if (BackgroundStopMode == "each_and_all" && accepted.SetEquals(current))
            Command("stop_background_task", new() { ["session_id"] = session, ["task_id"] = null });
        else
            foreach (var id in current.Where(accepted.Contains))
                Command("stop_background_task", new() { ["session_id"] = session, ["task_id"] = id });
    }

    private Node? MoveToBackground(string session, string item)
    {
        _ = ConversationControlsRevision;
        if (session != SessionId || !BackgroundOperable || item.Length == 0 ||
            !Flag(SessionStatus?["background_control"], "move_running") ||
            Elements(SessionStatus?["background_tasks"]).Any(t => Field(t["task"], "item_id") == item)) return null;
        return SubtleButton(L("background.move"), () =>
        {
            if (session == SessionId && BackgroundOperable && Flag(SessionStatus?["background_control"], "move_running"))
                Command("move_to_background", new() { ["session_id"] = session, ["item_id"] = item });
        }).TestId("move-to-background-" + item);
    }
}
