using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private async Task PrMergeDialog(JsonNode key, JsonNode snapshot, bool auto)
    {
        long generation = prGeneration;
        bool open = true;
        var busy = new Signal<bool>(false);
        await SettingsDialog(PrLabel(key, auto ? "pull_requests.merge.title_auto" : "pull_requests.merge.title"), close =>
        {
            var dialog = Fuju.Scope.CurrentScope!;
            var action = new Signal<JsonNode?>(null);
            var failed = new Signal<bool>(false);
            var selected = new Signal<string>("");
            var makeDefault = new Signal<bool>(false);
            var removeCredits = new Signal<bool>(ToolBool(Settings, "remove_agent_credits_on_merge"));
            string projectId = ToolString(SessionMeta, "project_id");
            var project = Projects.FirstOrDefault(p => ToolString(p, "id") == projectId);
            string preferred = ToolString(Settings?["project_merge_methods"], projectId);
            string Label(string field) => PrLabel(key, "pull_requests.merge." + field);
            string Method(string method) => Label("method_" + method);
            bool ShowCredits() => action.Value != null && !ToolBool(action.Value, "merge_queue") &&
                ToolBool(action.Value?["capabilities"], "merge_message") && selected.Value != "rebase";

            async Task Load()
            {
                failed.Value = false;
                action.Value = null;
                var result = await PrRead(key, "action_state").ConfigureAwait(false);
                window.Post(() =>
                {
                    if (!open || !PrIsCurrent(key, generation)) return;
                    var methods = ToolItems(result?["merge_methods"]).Select(m => m.ToString()).ToArray();
                    selected.Value = methods.Contains(preferred) ? preferred : methods.FirstOrDefault() ?? "";
                    action.Value = result;
                    failed.Value = result == null;
                });
            }
            async Task Confirm()
            {
                if (busy.Value || !PrIsCurrent(key, generation) || action.Value is not { } state || selected.Value.Length == 0 ||
                    !ToolBool(state, "can_merge") || ToolString(state, "head") is not { Length: > 0 } head) return;
                busy.Value = true;
                bool applied = false;
                try
                {
                    if (makeDefault.Value && project != null && selected.Value != preferred)
                        PatchSetting("project_merge_method", new JsonObject { ["project_id"] = projectId, ["method"] = selected.Value });
                    applied = await ApplyPrAction(key, "merge", new() { ["head"] = head, ["method"] = selected.Value,
                        ["auto"] = auto, ["remove_credits"] = ShowCredits() && removeCredits.Value });
                }
                catch (Exception error)
                {
                    var status = new RuntimeText(locale).Merge(key, null);
                    Error = error.Message;
                    NotifyRuntime(status.Message, status.Severity);
                }
                busy.Value = false;
                close(applied);
            }
            bool compact = Design.Compact;
            Node Fact(string field, Node value) => Row(Text(Label(field)).Width(104).FontSize(compact ? 14 : 12)
                    .LineHeight(compact ? 20 : 16).Color(Design.Muted), value.Grow()).AlignItems(Align.Start).Gap(8);
            TextNode Value(string value, bool mono = false) => Text(value).Font(mono ? Design.Mono : Design.Sans)
                .FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20).MaxLines(1);
            var facts = Column(Fact("host", Value(ToolString(key, "host"))), Fact("repository", Value(ToolString(key, "repository"), true)),
                Fact("pull_request", Value($"#{key["number"]} {snapshot["title"]}")),
                Fact("into", Value($"{snapshot["base_branch"]} ← {snapshot["head_branch"]}", true)),
                Fact("head", Dynamic(() => action.Value is { } state ? Value(string.Concat(ToolString(state, "head").Take(7)), true)
                    : Fuju.Fluent.FluentUI.ProgressRing().Width(16).Height(16)))).AlignItems(Align.Stretch).Gap(6);
            Node MethodOptions()
            {
                if (action.Value == null) return Fuju.Fluent.FluentUI.ProgressRing().Width(16).Height(16);
                var methods = ToolItems(action.Value["merge_methods"]).Select(m => m.ToString()).ToArray();
                if (methods.Length < 2) return Value(selected.Value == "" ? "" : Method(selected.Value));
                var choices = Row().Padding(2).CornerRadius(8).Background(Design.Secondary).AccessibleName(Label("method"));
                foreach (var method in methods)
                {
                    bool chosen = selected.Value == method;
                    string label = Label("segment_" + method);
                    var button = Row(Text(label).FontSize(compact ? 16 : 14).Color(chosen ? Design.Ink : Design.Muted))
                        .Height(compact ? 44 : 28).Grow().CornerRadius(6).Justify(Justify.Center).AlignItems(Align.Center)
                        .Clickable(() => selected.Value = method).Focusable().AccessibleName(label).Enabled(() => !busy.Value);
                    if (chosen) button.Background(Design.Popover);
                    choices.Add(button);
                }
                return choices;
            }
            var body = Column(facts, Fact("method", Dynamic(MethodOptions)),
                Show(() => project != null && selected.Value != "" && selected.Value != preferred, () =>
                    CheckBox(Label("make_default").Replace("%{method}", Label("segment_" + selected.Value)).Replace("%{project}", ToolString(project,"name")),
                        () => makeDefault.Value, v => makeDefault.Value = v).Enabled(() => !busy.Value)),
                Show(ShowCredits, () => Column(CheckBox(Label("remove_credits"), () => removeCredits.Value, v => removeCredits.Value = v).Enabled(() => !busy.Value),
                    Text(Label("remove_credits_caption")).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap()).Gap(4)),
                Dynamic(() => PrMergeNotes(key, snapshot, action.Value, auto, selected.Value)),
                Show(() => failed.Value, () => Column(Text(Label("load_failed")).Wrap(), AlertButton(L("pull_requests.detail.retry"), () => _ = Load(), outline: true))
                    .AlignItems(Align.Start).Gap(6))).AlignItems(Align.Stretch).Gap(12);
            string ConfirmLabel() => busy.Value ? Label(auto ? "enabling" : "merging") : ToolBool(action.Value, "merge_queue") ? Label("add_to_queue")
                : auto ? L("pull_requests.actions.enable_auto_merge") : selected.Value == "" ? L("pull_requests.actions.merge_now") : Method(selected.Value);
            var footer = Row(AlertButton(L("settings.cancel"), () => close(false), outline: true).Enabled(() => !busy.Value),
                Dynamic(() => AlertButton(ConfirmLabel(), () => _ = dialog.Run(Confirm), primary: true).Enabled(() =>
                    !busy.Value && ToolBool(action.Value, "can_merge") && selected.Value.Length > 0 && ToolString(action.Value, "head").Length > 0)))
                .Justify(Justify.End).AlignItems(Align.Center).Gap(8);
            window.Post(() => { if (open) _ = Load(); });
            return Column(ScrollView(body).MaxHeight(Math.Max(120, window.Size.Height * .85f - 122)), footer).AlignItems(Align.Stretch).Gap(16);
        }, closeButton: false, locked: () => busy.Value);
        open = false;
    }

    private Node? PrMergeNotes(JsonNode key, JsonNode snapshot, JsonNode? state, bool auto, string method)
    {
        if (state == null) return null;
        var notes = Column().AlignItems(Align.Stretch).Gap(6);
        void Note(string icon, ColorToken tone, string message) => notes.Add(Row(Design.Icon(icon, 14).Foreground(tone),
            Text(message).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted).Grow().Wrap()).Gap(8).AlignItems(Align.Start));
        if (ToolBool(state, "merge_queue")) Note("list-ordered", Design.InfoFill, PrLabel(key, "pull_requests.merge.queue_note"));
        else if (auto && method.Length > 0) Note("git-merge", Design.InfoFill, PrLabel(key, "pull_requests.merge.auto_note").Replace("%{method}", L("pull_requests.merge.method_" + method)));
        int failing = ToolItems(state["failing_checks"]).Count(), pending = (int?)state["pending_checks"] ?? 0;
        if (failing > 0) Note("circle-x", Design.Danger, L("pull_requests.merge." + (failing == 1 ? "checks_failing_one" : "checks_failing")).Replace("%{failed}", failing.ToString()));
        if (pending > 0) Note("circle-dashed", Design.Warning, L("pull_requests.merge." + (pending == 1 ? "checks_running_one" : "checks_running")).Replace("%{running}", pending.ToString()));
        if (ToolString(state, "merge_state") == "blocked") Note("message-square-warning", Design.Danger, L("pull_requests.actions.blocked"));
        if ((long?)state["behind_by"] is > 0 and var behind) Note("arrow-up-down", Design.Muted, L("pull_requests.merge.behind").Replace("%{count}", behind.ToString()).Replace("%{base}", ToolString(snapshot, "base_branch")));
        return notes.Children.IsEmpty ? null : notes;
    }
}
