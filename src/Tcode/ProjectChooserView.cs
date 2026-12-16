using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class ProjectChooser
    {
        private TextNode Detail(string text) => Text(text).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap();

        private string Machine => owner.IsLocalHost ? "" : owner.HostLabel?.Invoke() ?? owner.HostId;

        private Node Body()
        {
            string machine = Machine;
            editor = owner.ProjectPathField(TextField(() => typed.Value, Type)).ClearButton(false)
                .Placeholder(machine.Length == 0 ? L("add_project_placeholder") : L("add_project_placeholder_host").Replace("%{host}", machine))
                .AccessibleName(L("add_project")).TestId("add-project-input").OnKeyDown(e =>
                {
                    var choices = Choices();
                    var active = Highlighted(choices);
                    if (e.Key == Key.Enter)
                    {
                        e.Handled = true;
                        bool footer = e.Modifiers.HasFlag(OperatingSystem.IsMacOS() ? KeyModifiers.Meta : KeyModifiers.Control);
                        if (!footer && active?.Kind is "up" or "folder") Enter(active);
                        else _ = Submit(Primary());
                    }
                    else if (e.Key == Key.Tab && active?.Kind == "folder")
                    {
                        e.Handled = true;
                        Enter(active);
                    }
                    else if ((e.Key == Key.ArrowDown || e.Key == Key.ArrowUp) && choices.Count > 0)
                    {
                        e.Handled = true;
                        int i = active == null ? -1 : choices.IndexOf(active);
                        int target = e.Key == Key.ArrowUp ? i - 1 : Math.Min(choices.Count-1, i+1);
                        if (target >= 0)
                        {
                            var next = choices[target];
                            selected.Value = next.Kind + next.Path;
                            options.ScrollTo(0, Math.Max(0, (target-3) * 32));
                        }
                    }
                });
            var path = Column(editor).Gap(4).AlignItems(Align.Stretch);
            if (machine.Length != 0) path.Add(Detail(L("host_path_hint").Replace("%{host}", machine)));
            options = ScrollView(Dynamic(List)).Height(Math.Clamp(owner.window.Size.Height - 300, 40, 340))
                .Role(SemanticRole.ListBox).AccessibleName(L("add_project")).TestId("add-project-choices");
            owner.window.Post(() => { if (editor.IsMounted) editor.Focus(); });
            var body = Column(path, Show(() => failure.Value.Length > 0, () => Text(() => failure.Value).Color(Design.Danger).FontSize(12).Wrap()),
                options, Show(() => loading.Value || (typed.Value.Trim().Length == 0 && scanning.Value),
                    () => ProgressBar()))
                .AlignItems(Align.Stretch).Gap(8);
            if (!Design.Compact) body.Add(Detail(L("add_project_keys").Replace("%{modifier}", OperatingSystem.IsMacOS() ? "⌘" : "Ctrl")));
            return Column(body, Dynamic(Footer)).Gap(16).AlignItems(Align.Stretch);
        }

        private ScrollViewNode options = null!;

        private Node Section(string name, string detail) =>
            Row(Text(name).FontSize(12).LineHeight(16).FontWeight(500).Color(Design.Muted),
                Text(detail).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1).Grow()).AlignItems(Align.Center).Gap(8).Padding(8, 4);

        private Node List()
        {
            _ = owner.IndexRevision;
            var choices = Choices();
            var active = Highlighted(choices);
            var body = Column().AlignItems(Align.Stretch);
            var (directory, _) = Target();
            string shown = Field(listing.Value, "directory") is { Length: > 0 } actual ? Trailing(actual) : directory;
            var recentJobs = choices.Where(c => c.Kind == "recent").ToList();
            if (recentJobs.Count > 0)
                body.Add(Section(Machine.Length == 0 ? L("recent_activity") : L("recent_activity_host").Replace("%{host}", Machine), L("recent_section_hint")));
            foreach (var row in recentJobs) body.Add(Option(row, active, shown));
            body.Add(Section(L("folders"), shown));
            foreach (var row in choices.Where(c => c.Kind != "recent")) body.Add(Option(row, active, shown));
            string? note = null;
            bool danger = false;
            if (listingError.Value.Length > 0)
            {
                if (Clean(directory) == Clean(NewDirectory)) note = L("new_folder_missing");
                else { note = L("folders_failed").Replace("%{reason}", listingError.Value); danger = true; }
            }
            else if (typed.Value.Trim().Length == 0)
            {
                if (recentError.Value.Length > 0) { note = L("recent_failed").Replace("%{reason}", recentError.Value); danger = true; }
                else if (Elements(recents.Value?["unreadable"]).Any())
                    note = L("recent_unreadable").Replace("%{tools}", string.Join(", ", Elements(recents.Value?["unreadable"]).Select(x => SourceName(x.ToString()))));
            }
            if (note != null)
                body.Add(Text(note).FontSize(12).LineHeight(16).Color(danger ? Design.Danger : Design.Muted).Padding(8, 4).Wrap());
            return body;
        }

        private Node Option(Choice choice, Choice? active, string shown)
        {
            string icon = choice.Kind switch { "recent" => "history", "up" => "corner-left-up", "create" => "plus", _ => "folder" };
            string label = choice.Kind != "create" ? choice.Label : L(Clean(Target().Directory) == Clean(NewDirectory) ? "create_in_folder_row" : "create_here_row")
                .Replace("%{name}", choice.Label).Replace("%{path}", Clean(shown));
            var row = Row(Design.Icon(icon, 16).Foreground(choice.Kind == "create" ? Design.Blue : Design.Muted),
                Text(label).FontSize(14).LineHeight(20).Color(choice.Kind == "create" ? Design.Blue : Design.Ink).MaxLines(1).Grow())
                .Height(32).Padding(8, 0).Gap(8).AlignItems(Align.Center).CornerRadius(8).Hover(s => s.Background(Design.Hover))
                .Role(SemanticRole.ListBoxOption).AccessibleName(label).Semantics(s => s.Selected(active == choice))
                .TestId("add-project-" + choice.Kind + (choice.Kind == "folder" ? "-" + choice.Label : ""));
            if (choice.Existing) row.Add(Detail(L("already_project")));
            if (choice.Recent is { } recent)
            {
                int count = Elements(recent["threads"]).Count();
                row.Add(Detail(count == 1 ? L("recent_import_count_one") : L("recent_import_count").Replace("%{count}", count.ToString())));
                row.Add(Detail(owner.TimeLabel(((long?)recent["last_active_ms"] ?? 0)/1000)));
            }
            if (choice == active) row.Background(Design.Active);
            row.Clickable(() =>
            {
                if (choice.Kind is "up" or "folder") Enter(choice);
                else if (choice.Kind == "recent") selected.Value = choice.Kind + choice.Path;
                else _ = Submit(choice);
            });
            if (choice.Kind == "recent") row.OnDoubleClick(() => _ = Submit(choice));
            return row;
        }

        private static string SourceName(string source) => source switch
        {
            "claude_code" => "Claude Code", "claude_desktop" => "Claude Desktop", "claude_agent_sdk" => "Claude Agent SDK",
            "t3_code" => "T3 Code", "codex_cli" => "Codex CLI", "codex_desktop" => "Codex Desktop", _ => source
        };

        private Node Footer()
        {
            _ = owner.IndexRevision;
            var choice = Primary();
            string summary = choice == null ? L("summary_empty") : L(choice.Kind switch
            {
                "create" => "summary_create", "recent" => "summary_recent", _ => choice.Existing ? "summary_open" : "summary_add"
            }).Replace("%{path}", Clean(choice.Path));
            if (choice?.Recent?["threads"] is JsonArray threads)
                summary = summary.Replace("%{count}", threads.Count.ToString()).Replace("%{tools}", string.Join(", ",
                    Elements(threads).GroupBy(item => Field(item, "source")).Select(group => L(group.Count() == 1 ? "recent_tool_threads_one" : "recent_tool_threads")
                        .Replace("%{tool}", SourceName(group.Key)).Replace("%{count}", group.Count().ToString()))));
            string action = L(choice?.Kind switch { "create" => "action_create", "recent" => "action_recent", _ => choice?.Existing == true ? "open" : "action_add" });
            var description = Detail(summary).MaxLines(4).ToolTip(summary).TestId("add-project-summary");
            var actions = Row(owner.AlertButton(L("cancel"), () => close?.Invoke(false)),
                owner.AlertButton(action, () => _ = Submit(Primary()), primary: true)
                    .Enabled(() => choice != null && !busy.Value).TestId("add-project-apply")).Gap(8);
            if (owner.window.Size.Width < 620)
                return Column(description, actions.AlignSelf(Align.End)).AlignItems(Align.Stretch).Gap(8);
            return Row(description.Grow(), actions).Gap(12).AlignItems(Align.Center);
        }
    }
}
