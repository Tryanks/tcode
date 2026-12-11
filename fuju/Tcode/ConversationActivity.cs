using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SessionActivity()
    {
        string id = SessionId;
        var panel = Column().Gap(4).AlignItems(Align.Stretch);
        if (SessionStatus?["injected_tools"] is { } injected)
            panel.Add(Expander(L("pull_requests.agent_sees"), () =>
            {
                var details = Column().Gap(4);
                if (!Flag(injected, "attached")) details.Add(Text(L("pull_requests.agent_not_attached")).Wrap());
                foreach (var tool in Elements(injected["tools"]).OfType<JsonArray>().Where(t => t.Count == 2))
                    details.Add(Text(tool[0]?.ToString() + " · " + tool[1]?.ToString()).Wrap().Selectable());
                foreach (var instruction in Elements(injected["instructions"]))
                    details.Add(Text(Field(instruction, "text")).Wrap().Selectable());
                return details;
            }));
        if (SessionStatus?["goal"] is { } goal)
            panel.Add(Text(L("composer.goal_header").Replace("%{status}", L("composer.goal_" + Field(goal, "status"))) + " · " + Field(goal, "objective")).Wrap());
        if (SessionStatus?["turn_retry"] is { } retry)
            panel.Add(Button(L("chat.capacity_retry.retry"), () => Command("retry_turn",
                new() { ["session_id"] = id, ["turn_id"] = Field(retry, "turn_id") })).Enabled(!ViewOnly));
        var tasks = Elements(SessionStatus?["background_tasks"]).ToArray();
        var agents = Elements(SessionStatus?["native_subagents"]).ToArray();
        if (tasks.Length != 0 || agents.Length != 0)
            panel.Add(Expander(L("background.title"), () =>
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
            }));
        if (SessionStatus?["usage"] is { } usage)
        {
            var rows = Column().Gap(4);
            foreach (var (field, label) in new[]{("used_tokens","composer.context_latest"),("context_window","composer.context_window_title"),("total_processed_tokens","composer.total_processed")})
                if (usage[field] is { } amount) rows.Add(Text(L(label) + " · " + amount));
            panel.Add(Expander(L("usage.title"), () => rows));
        }
        int index = 0;
        foreach (var review in Elements(SessionStatus?["review_comment_drafts"]))
        {
            int row = index++;
            panel.Add(Wrap(Text(Field(review, "file") + " · " + Field(review, "text")).Wrap(),
                Button(L("composer.remove_context"), () => Command("remove_review_comment",
                    new() { ["session_id"] = id, ["index"] = row })).Enabled(!ViewOnly)));
        }
        return panel;
    }

    private async Task SuggestComposerContent(string host, string session, MessageDraft draft)
    {
        var filter = new Signal<string>("");
        var entries = new Signal<JsonNode[]>([]);
        var selected = new Signal<string>("");
        var commands = Elements(SessionStatus?["provider_commands"]).Select(command =>
        {
            string trigger = Field(command, "kind") == "skill" ? "$" : "/";
            return (trigger + Field(command, "name").TrimStart('/', '$'), Field(command, "description"));
        }).ToList();
        commands.Add(("/later", L("composer.cmd_later_desc")));
        commands.Add(("/model", L("composer.cmd_model_desc")));
        if (Flag(SessionStatus, "manual_compaction")) commands.Add(("/compact", L("composer.cmd_compact_desc")));
        if (SessionStatus?["goal_control"] != null) commands.Add(("/goal", L("composer.cmd_goal_desc")));
        async Task LoadFiles()
        {
            var answer = await Query("list_active_workspace", new() { ["session_id"] = session });
            if (host == HostId && SessionId == session)
                entries.Value = Elements(answer?["content"]?["entries"]).ToArray();
        }
        _ = LoadFiles();
        if (!await Form(L("composer.trigger_results"), Column(
            TextField(() => filter.Value, term => filter.Value = term).Placeholder(L("sidebar.search")),
            List(() =>
            {
                var term = filter.Value.Trim();
                return commands.Concat(entries.Value.Select(file => ("@" + Field(file, "rel_path"), "")))
                    .Where(row => row.Item1.Contains(term, StringComparison.OrdinalIgnoreCase))
                    .Take(250).DistinctBy(row => row.Item1);
            }, row => row.Item1, row => ToggleButton(row.Item1, () => selected.Value == row.Item1,
                active => selected.Value = active ? row.Item1 : "").AccessibleDescription(row.Item2)).Height(260)),
            "composer.context_window_apply")) return;
        if (selected.Value.Length != 0 && host == HostId && session == SessionId)
            UpdateMessageText(session, draft, (draft.Text.Value.TrimEnd() + " " + selected.Value + " ").TrimStart());
    }
}
