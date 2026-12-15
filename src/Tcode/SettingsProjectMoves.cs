using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private JsonNode? projectMoves;
    private string? watchingMove;

    private string GroupMachineTitle(string id)
    {
        var member = Entries(Hosting?["group"]?["machines"]).FirstOrDefault(m => Field(m, "id") == id);
        return OptionalValue(Field(member, "label")) ?? OptionalValue(Field(member, "name")) ?? id;
    }

    private JsonNode? MovingProject(string id) => Entries(projectMoves?["moving"]).FirstOrDefault(m => Field(m, "project_id") == id);

    private void UpdateProjectMoves(JsonNode? next)
    {
        var previous = projectMoves;
        projectMoves = next;
        if (!Entries(previous?["moving"]).Select(m => Field(m, "project_id")).ToHashSet()
            .SetEquals(Entries(next?["moving"]).Select(m => Field(m, "project_id")))) ProjectSectionsRevision++;
        if (previous == null || next == null) return;
        var known = Entries(previous["ended"]).Select(m => Field(m, "move_id")).ToHashSet();
        foreach (var result in Entries(next["ended"]))
        {
            if (known.Contains(Field(result, "move_id")) || watchingMove == Field(result, "project_id")) continue;
            string name = Field(result, "project_name");
            bool moved = Field(result["outcome"], "type") == "moved";
            _ = ShowWorkspaceNotice(L(moved ? "machines.move.moved" : "machines.move.cancelled")
                .Replace("%{project}", name).Replace("%{machine}", GroupMachineTitle(Field(result, "machine"))),
                moved, CanOpenMove(result) ? () => OpenMove(result) : null);
        }
    }

    private async Task ShowProjectMove(string id, string name, string? moveId = null)
    {
        if (Unmounted.IsCancellationRequested || watchingMove != null) return;
        watchingMove = id;
        await SettingsDialog(L("machines.move.progress_title").Replace("%{project}", name), close =>
            Column(Dynamic(() =>
            {
                _ = SettingsRevision;
                if (MovingProject(id) is { } move && (moveId == null || Field(move, "move_id") == moveId))
                {
                    moveId = Field(move, "move_id");
                    return MoveProgress(move, name);
                }
                var result = Entries(projectMoves?["ended"]).LastOrDefault(m => Field(m, "project_id") == id
                    && (moveId == null || Field(m, "move_id") == moveId));
                if (result != null) return MoveResult(result, () => close(true));
                return Text(L(ViewOnly || moveId != null ? "machines.move.already_ended" : "machines.move.working")).Wrap();
            }), Row(AlertButton(L("machines.move.close"), () => close(false))).Justify(Justify.End))
                .AlignItems(Align.Stretch).Gap(16));
        watchingMove = null;
    }

    private IEnumerable<Node> ProjectMoveRows()
    {
        foreach (var move in Entries(projectMoves?["moving"]))
        {
            string id = Field(move, "project_id");
            string title = (string?)Common.Projects.GetValueOrDefault(id)?["name"] ?? id;
            yield return Column(Text(title).FontSize(18), MoveProgress(move, title)).Gap(6);
        }
        foreach (var result in Entries(projectMoves?["ended"]).Reverse())
            yield return Column(Text(Field(result, "project_name")).FontSize(18), MoveResult(result)).Gap(6);
    }

    private Node MoveProgress(JsonNode move, string title)
    {
        string project = Field(move, "project_id");
        string machine = GroupMachineTitle(Field(move, "machine"));
        string phase = Field(move, "phase");
        bool force = Flag(move, "commit_unknown");
        long done = (long?)move["done"] ?? 0, total = (long?)move["total"] ?? 0;
        double percent = total > 0 ? Math.Clamp(100.0 * done / total, 0, 100) : 0;
        string line = phase switch
        {
            "sending_code" or "sending_threads" => L("machines.move.status_sending").Replace("%{percent}", percent.ToString("F0")),
            "committing" => L("machines.move.status_finishing"),
            "cancelling" => L("machines.move.status_cancelling"),
            "paused" when (string?)move["paused"]?["type"] is { } reason => L("machines.move.paused." + reason)
                .Replace("%{reason}", Field(move["paused"]?["content"], "message")),
            "paused" => L("machines.move.status_paused_bare"),
            _ => L("machines.move.status_preparing")
        };
        var rows = Column(Text(line.Replace("%{machine}", machine)).Wrap()).Gap(8).AlignItems(Align.Stretch);
        if (phase is "sending_code" or "sending_threads" && total > 0)
        {
            rows.Add(ProgressBar(() => percent));
            rows.Add(SettingsDetailText(L("machines.move.bytes").Replace("%{done}", DiskSize(move["done"]))
                .Replace("%{total}", DiskSize(move["total"]))));
        }
        else if (phase != "paused") rows.Add(ProgressBar());
        if (force) rows.Add(Text(L("machines.move.commit_unknown").Replace("%{machine}", machine)).Wrap());
        if (phase == "paused")
            rows.Add(Button(L("machines.move.try_again"), () => Command("resume_project_move", new() { ["project_id"] = project })));
        if (phase != "cancelling")
            rows.Add(Button(L(force ? "machines.move.force" : "machines.move.cancel"), async ct => await
                ConfirmSetting(L(force ? "machines.move.force_title" : "machines.move.cancel_title").Replace("%{project}", title),
                    L(force ? "machines.move.force_description" : "machines.move.cancel_description").Replace("%{machine}", machine),
                    force ? "machines.move.force" : "machines.move.cancel", () =>
                    {
                        if (Field(MovingProject(project), "move_id") == Field(move, "move_id"))
                            Command("cancel_project_move", new() { ["project_id"] = project, ["force"] = force });
                    })));
        return rows;
    }

    private bool CanOpenMove(JsonNode result) => !OperatingSystem.IsBrowser() && ActivateRemoteThread != null &&
        Field(result["outcome"], "type") == "moved";

    private void OpenMove(JsonNode result)
    {
        string thread = Entries(result["thread_ids"]).Select(item => item.ToString()).FirstOrDefault() ?? "";
        ActivateRemoteThread?.Invoke(Field(result, "machine"), thread, null);
    }

    private Node MoveResult(JsonNode result, Action? close = null)
    {
        string outcome = Field(result["outcome"], "type") == "moved" ? "ended_moved" :
            Flag(result["outcome"]?["content"], "forced") ? "ended_forced" : "ended_cancelled";
        string machine = GroupMachineTitle(Field(result, "machine"));
        var row = Column(Text(L("machines.move." + outcome).Replace("%{machine}", machine)).Wrap()).Gap(6);
        if (CanOpenMove(result))
            row.Add(Button(L("machines.move.open_machine").Replace("%{machine}", machine), () =>
            {
                close?.Invoke();
                OpenMove(result);
            }).TestId("open-project-move"));
        return row;
    }
}
