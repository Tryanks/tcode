using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private JsonNode? PrStackFor(JsonNode key) => ToolItems(SessionMeta?["pull_requests"])
        .Where(item => ToolString(item, "source") != "dismissed" && ToolString(item["key"], "host") == ToolString(key, "host") &&
            ToolString(item["key"], "repository") == ToolString(key, "repository"))
        .Select(item => item["stack"]?["stack"])
        .FirstOrDefault(stack => ToolItems(stack?["layers"]).Any(layer => JsonNode.DeepEquals(layer["number"], key["number"])));

    private Node? PrPrimary(JsonNode key, JsonNode? link, JsonNode? snapshot)
    {
        if (ViewOnly || prActionState is not { } state || snapshot == null || ToolString(snapshot, "state") != "open") return null;
        bool compact = Design.Compact;
        string Label(string field) => PrLabel(key, "pull_requests." + field);
        Node ActionButton(string icon, string label, Action run) => Row(Design.Icon(icon, compact ? 16 : 14).Foreground(Color.White),
                Text(label).FontSize(compact ? 16 : 14).Color(Color.White)).Focusable().Height(compact ? 44 : 28)
            .Padding(compact ? 12 : 8, 0).Gap(6).CornerRadius(8).Background(Design.Blue).AlignItems(Align.Center).Justify(Justify.Center)
            .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(Label("actions.primary_label").Replace("%{label}", label))
            .Enabled(() => prActionPending is not { IsCompleted: false }).Clickable(run);
        Node Status(string icon, string label) => Row(Design.Icon(icon, 14).Foreground(Design.InfoFill),
            Text(label).FontSize(compact ? 14 : 12).Color(Design.InfoFill)).AlignItems(Align.Center).Gap(4).Padding(8, 2)
            .CornerRadius(6).Background(window.Theme.Get(Design.InfoFill).WithAlpha(.1f));

        string mergeState = ToolString(state, "merge_state");
        bool conflict = mergeState == "dirty" || (mergeState is "" or "unknown") && ToolString(snapshot,"mergeability") == "conflicting";
        bool draft = ToolBool(snapshot, "is_draft");
        var failed = ToolItems(state["failing_checks"]).Select(c => c.ToString()).ToArray();
        var capabilities = state["capabilities"];
        if (conflict || (!draft && failed.Length > 0))
        {
            bool canAsk = SessionStatus != null && !Flag(SessionStatus, "conversation_read_only") && SessionMeta is { } thread &&
                thread["archived_at"] == null && !IsRowSettled(thread);
            var choices = new List<MenuEntry> { MenuFlyoutItem(Label(canAsk ? "actions.ask_agent" : "actions.thread_unavailable"), WindowMenuAnchor.Action(window, () =>
            {
                var message = conflict ? Label("actions.ask_conflicts").Replace("%{head}", ToolString(snapshot,"head_branch"))
                    .Replace("%{base}", ToolString(snapshot,"base_branch")) : Label("actions.ask_checks").Replace("%{names}", string.Join(", ", failed));
                var composer = CurrentMessageDraft();
                UpdateMessageText(SessionId, composer, composer.Text.Value.Length == 0 ? message : composer.Text.Value + "\n\n" + message);
                if (compact) CloseTool();
            }), isEnabled: () => canAsk) };
            string forge = PrHost(key).Name;
            string? suffix = (forge, conflict) switch { ("GitHub", true) => "/conflicts", ("GitHub", false) => "/checks",
                ("GitLab", false) => "/pipelines", (_, true) => "", _ => null };
            if (suffix != null && (string?)link?["url"] is { Length: > 0 } url)
                choices.Add(MenuFlyoutItem(Label(suffix == "" ? "open_on_host" : conflict ? "actions.resolve_on_host" : "actions.checks_on_host"),
                    () => _ = OpenExternal(url + suffix)));
            return ActionButton(conflict ? "git-merge" : "circle-x", Label(conflict ? "actions.resolve_conflicts" : "actions.fix_checks"), () => { }).MenuFlyout(choices.ToArray());
        }
        if (draft) return ToolBool(state, "can_update") && ToolBool(capabilities, "draft")
            ? ActionButton("git-pull-request", Label("actions.ready"), () => _ = ApplyPrAction(key,"ready_for_review")) : null;
        if ((string?)state["auto_merge"] is { } method) return Status("git-merge", Label("actions.auto_merge_on").Replace("%{method}", Label("merge.method_" + method)));
        if (ToolBool(state, "queued")) return Status("list-ordered", state["queue_position"] is { } position
            ? Label("actions.queued_position").Replace("%{position}", position.ToString()) : Label("actions.queued"));
        if (PrStackFor(key) is { } stack)
        {
            var op = ToolItems(SessionMeta?["pull_request_operations"]).FirstOrDefault(o => JsonNode.DeepEquals(o["stack"], stack["number"]) &&
                ToolString(o,"host") == ToolString(key,"host") && ToolString(o,"repository") == ToolString(key,"repository"));
            if (op != null) return Status("layers", Label(ToolString(op["kind"],"type") == "rebasing" ? "stack.disabled_rebasing" : "stack.disabled_merging"));
            if (!ToolBool(state,"can_merge")) return null;
            return ActionButton("git-merge", Label("stack.merge"), () => _ = ChangePrStack(key,false));
        }
        if (ToolString(link?["stack"], "status") != "none") return null;
        if (mergeState == "behind" && ToolBool(state, "can_update_branch") && ToolBool(capabilities,"update_branch"))
        {
            bool rebase = !ToolBool(capabilities, "update_merge");
            return ActionButton("arrow-up-down", Label(rebase ? "actions.update_rebase_menu" : "actions.update_branch"),
                () => _ = UpdatePrBranch(key, snapshot, state, rebase));
        }
        if (!ToolBool(state,"can_merge")) return null;
        bool queue = ToolBool(state,"merge_queue");
        bool auto = !queue && (int?)state["pending_checks"] > 0 && ToolBool(state,"auto_merge_allowed") && ToolBool(capabilities,"auto_merge");
        var methods = ToolItems(state["merge_methods"]).Select(m => m.ToString()).ToArray();
        if (methods.Length == 0 || (!auto && !queue && mergeState is not ("clean" or "unstable" or "has_hooks"))) return null;
        string preferred = ToolString(Settings?["project_merge_methods"], ToolString(SessionMeta,"project_id"));
        string label = auto ? Label("actions.enable_auto_merge") : queue ? Label("merge.merge_when_ready") : Label("merge.method_" + (methods.Contains(preferred) ? preferred : methods[0]));
        return ActionButton("git-merge", label, () => _ = PrMergeDialog(key,snapshot,auto));
    }

    private async Task UpdatePrBranch(JsonNode key, JsonNode snapshot, JsonNode state, bool rebase)
    {
        long generation = prGeneration;
        string Translate(string field) => PrLabel(key,"pull_requests.actions." + field).Replace("%{base}", ToolString(snapshot,"base_branch"))
            .Replace("%{head}", ToolString(snapshot,"head_branch"));
        if (rebase && !await ConfirmAction(this, conversationScope, Unmounted, L("settings.cancel"), Translate("rebase_title"), Translate("rebase_desc"), Translate("update_rebase"), false)) return;
        if (PrIsCurrent(key,generation)) await ApplyPrAction(key,"update_branch",new() { ["head"] = state["head"]?.DeepClone(), ["rebase"] = rebase });
    }
}
