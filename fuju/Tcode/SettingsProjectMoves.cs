using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private string GroupMachineTitle(string id)
    {
        var member = Entries(Hosting?["group"]?["machines"]).FirstOrDefault(m => (string?)m["id"] == id);
        return (string?)(member?["label"] ?? member?["name"]) ?? id;
    }

    private IEnumerable<Node> ProjectMoveRows()
    {
        foreach (var move in Entries(projectMoves?["moving"]))
        {
            string project = move["project_id"]!.ToString();
            string machine = GroupMachineTitle(move["machine"]!.ToString());
            string title = (string?)Common.Projects.GetValueOrDefault(project)?["name"] ?? project;
            string? phase = (string?)move["phase"];
            bool force = (bool?)move["commit_unknown"] == true;
            long done = (long?)move["done"] ?? 0, total = (long?)move["total"] ?? 0;
            string line = phase switch
            {
                "sending_code" or "sending_threads" => L("machines.move.status_sending")
                    .Replace("%{percent}", (total > 0 ? (100.0 * done / total).ToString("F0") : "0")),
                "committing" => L("machines.move.status_finishing"),
                "cancelling" => L("machines.move.status_cancelling"),
                "paused" when (string?)move["paused"]?["type"] is { } reason => L("machines.move.paused." + reason)
                    .Replace("%{reason}", (string?)move["paused"]?["content"]?["message"] ?? ""),
                "paused" => L("machines.move.status_paused_bare"),
                _ => L("machines.move.status_preparing")
            };
            var rows = new List<Node> { Text(title).FontSize(18), Text(line.Replace("%{machine}", machine)).Wrap() };
            if (phase == "sending_code" && total > 0)
                rows.Add(Text(L("machines.move.bytes").Replace("%{done}", DiskSize(move["done"])).Replace("%{total}", DiskSize(move["total"]))));
            if (force) rows.Add(Text(L("machines.move.commit_unknown").Replace("%{machine}", machine)).Wrap());
            if (phase == "paused" && !force)
                rows.Add(Button(L("machines.move.try_again"), () => Command("resume_project_move", new() { ["project_id"] = project })));
            if (phase != "cancelling")
                rows.Add(Button(L(force ? "machines.move.force" : "machines.move.cancel"), async ct => await
                    ConfirmSetting(L(force ? "machines.move.force_title" : "machines.move.cancel_title").Replace("%{project}", title),
                        L(force ? "machines.move.force_description" : "machines.move.cancel_description").Replace("%{machine}", machine),
                        force ? "machines.move.force" : "machines.move.cancel", () => Command("cancel_project_move",
                            new() { ["project_id"] = project, ["force"] = force }))));
            yield return Column(rows.ToArray()).Gap(5);
        }
        foreach (var ended in Entries(projectMoves?["ended"]))
        {
            string outcome = (string?)ended["outcome"]?["type"] == "moved" ? "ended_moved" :
                (bool?)ended["outcome"]?["content"]?["forced"] == true ? "ended_forced" : "ended_cancelled";
            yield return Text(ended["project_name"] + " · " + L("machines.move." + outcome)
                .Replace("%{machine}", GroupMachineTitle(ended["machine"]!.ToString()))).Wrap();
        }
    }
}
