using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node BackgroundActivityRows(string id, IEnumerable<JsonNode> tasks, IEnumerable<JsonNode> agents)
    {
        var rows = Column().Gap(4);
        string canStop = Field(SessionStatus?["background_control"], "stop");
        foreach (var task in tasks)
        {
            string name = Field(task["task"], "name");
            var row = Wrap(Text(name).Wrap()).Gap(4);
            if (!Flag(task, "ended") && !ViewOnly && canStop is "each" or "each_and_all")
                row.Add(Button(L("background.stop_task"), async () =>
                {
                    if (await Dialog.Show(L("background.stop_confirm_title_one"), name, L("background.stop_confirm"), close: L("settings.cancel")) == ContentDialogResult.Primary)
                        Command("stop_background_task", new() { ["session_id"] = id, ["task_id"] = Field(task["task"], "id") });
                }));
            rows.Add(row);
        }
        foreach (var agent in agents)
            rows.Add(Text(Field(agent, "agent_type") + " · " + Field(agent, "description") + " · " + Field(agent, "status")).Wrap());
        return rows;
    }
}
