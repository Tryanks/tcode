using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node PrMetadata(JsonNode key, JsonNode conversation)
    {
        var panel = Column().AlignItems(Align.Stretch).Gap(4);
        bool supportsLabels = ToolBool(conversation["capabilities"], "labels");
        bool editReviewers = !ViewOnly && ToolBool(conversation["permissions"], "request_reviewers");
        bool editLabels = !ViewOnly && supportsLabels && ToolBool(conversation["permissions"], "label");
        bool compact = Design.Compact;
        int font = compact ? 14 : 12;
        if (!editReviewers && !editLabels && !ToolItems(conversation["reviewers"]).Any() && !ToolItems(conversation["labels"]).Any())
            return panel;

        void AddRow(bool reviewers, bool editable)
        {
            var title = L(reviewers ? "pull_requests.meta.reviewers" : "pull_requests.meta.labels");
            var row = Wrap().AlignItems(Align.Center).Gap(8);
            row.Add(Row(Design.Icon(reviewers ? "users" : "tag", 14).Foreground(Design.Muted),
                Text(title).FontSize(font).Color(Design.Muted)).MinWidth(72).Gap(4).AlignItems(Align.Center));
            var entries = ToolItems(conversation[reviewers ? "reviewers" : "labels"]).ToArray();
            if (entries.Length == 0)
                row.Add(Text(L(reviewers ? "pull_requests.meta.no_reviewers" : "pull_requests.meta.no_labels")).FontSize(font).Color(Design.Muted));
            foreach (var item in entries)
            {
                if (reviewers)
                {
                    string login = ToolString(item["reviewer"], "login");
                    string verdict = ToolString(item, "verdict");
                    var icon = verdict switch { "approved" => "circle-check", "changes_requested" => "circle-alert", _ => "user" };
                    row.Add(Row(Design.Icon(icon, 13), Text(login).FontSize(font)).AlignItems(Align.Center).Gap(4));
                }
                else
                {
                    Color tint = uint.TryParse(ToolString(item, "color").TrimStart('#'), System.Globalization.NumberStyles.HexNumber,
                        System.Globalization.CultureInfo.InvariantCulture, out uint rgb) ? Color.Hex(rgb) : window.Theme.Get(Design.Muted);
                    row.Add(Row(Spacer().Width(10).Height(10).CornerRadius(5).Background(tint),
                        Text(ToolString(item, "name")).FontSize(12)).Gap(4).AlignItems(Align.Center).Height(18).Padding(6, 0)
                        .Background(Design.Secondary).Border(1, Design.Border).CornerRadius(6).ToolTip(ToolString(item, "description")));
                }
            }
            if (editable)
            {
                var edit = Row(Text(L("pull_requests.meta.edit")).FontSize(12)).Height(compact ? 32 : 20)
                    .AlignItems(Align.Center).Padding(6, 0).CornerRadius(6).Hover(v => v.Background(Design.Hover));
                edit.Clickable(() => _ = PickPrMetadata(key, reviewers, edit.BoundsInWindow));
                row.Add(edit.AccessibleName(title + " · " + L("pull_requests.meta.edit")));
            }
            panel.Add(row);
        }
        AddRow(true, editReviewers);
        if (supportsLabels || ToolItems(conversation["labels"]).Any()) AddRow(false, editLabels);
        panel.Add(Spacer().Height(1).Background(Design.Border));
        return panel.Padding(0, 8, 0, 0);
    }

    private async Task PickPrMetadata(JsonNode key, bool reviewers, Rect anchor)
    {
        var generation = prGeneration;
        if (!PrIsCurrent(key, generation)) return;
        string title = L(reviewers ? "pull_requests.meta.reviewers_title" : "pull_requests.meta.labels_title");
        string query = reviewers ? "reviewer_candidates" : "label_candidates";
        string filterLabel = L(reviewers ? "pull_requests.meta.reviewers_search" : "pull_requests.meta.labels_search");
        var answer = new Signal<JsonNode?>(null);
        var failure = new Signal<string>("");
        var filter = new Signal<string>("");
        var applying = new Signal<bool>(false);
        var selected = new Dictionary<string, Signal<bool>>(StringComparer.Ordinal);
        bool open = true;
        async Task Load()
        {
            var result = await PrRead(key, query, onError: reason => { if (open) failure.Value = reason; });
            if (open && PrIsCurrent(key, generation)) answer.Value = result;
        }
        await SettingsDialog(title, close =>
        {
            var input = TextField(() => filter.Value, value => filter.Value = value).Placeholder(filterLabel)
                .AccessibleName(filterLabel).Height(32);
            JsonNode? Identity(JsonNode item) => reviewers ? item["reviewer"] : item["id"];
            string Name(JsonNode item) => reviewers ? ToolString(item["reviewer"], "login") : ToolString(item, "name");
            bool Applied(JsonNode item) => ToolBool(item, reviewers ? "requested" : "applied");
            IEnumerable<JsonNode> Entries() => ToolItems(answer.Value?[reviewers ? "reviewers" : "labels"]);
            Signal<bool> Selection(JsonNode item)
            {
                string id = Identity(item)?.ToJsonString() ?? "";
                if (!selected.TryGetValue(id, out var value)) selected[id] = value = new(Applied(item));
                return value;
            }
            bool Changed() => Entries().Any(item => Selection(item).Value != Applied(item));
            async Task Apply()
            {
                if (applying.Value || !Changed() || !PrIsCurrent(key, generation)) return;
                var added = new JsonArray();
                var removed = new JsonArray();
                foreach (var item in Entries())
                {
                    if (Identity(item) is { } value && Selection(item).Value != Applied(item))
                        (Applied(item) ? removed : added).Add(value.DeepClone());
                }
                applying.Value = true;
                bool ok = await ApplyPrAction(key, reviewers ? "set_reviewers" : "set_labels",
                    new() { ["add"] = added, ["remove"] = removed });
                applying.Value = false;
                if (ok) close(true);
            }
            var items = Dynamic(() =>
            {
                if (failure.Value.Length > 0)
                    return Text(L("pull_requests.meta.read_failed").Replace("%{reason}", failure.Value)).Wrap().Color(Design.Warning).Padding(8);
                if (answer.Value == null) return Text(L("pull_requests.meta.loading")).Color(Design.Muted).Padding(8);
                var visible = Entries().Where(item =>
                    Name(item).Contains(filter.Value, StringComparison.OrdinalIgnoreCase) ||
                    ToolString(item, reviewers ? "name" : "description").Contains(filter.Value, StringComparison.OrdinalIgnoreCase)).ToList();
                var options = Column().Gap(2).AlignItems(Align.Stretch);
                foreach (var item in visible)
                {
                    var checkedValue = Selection(item);
                    options.Add(CheckBox(Name(item), () => checkedValue.Value, value => checkedValue.Value = value)
                        .Height(Design.Compact ? 44 : 32));
                }
                if (visible.Count == 0)
                    options.Add(Text(L("pull_requests.meta." + (reviewers ? "reviewers_" : "labels_") +
                        (Entries().Any() ? "no_match" : "empty"))).FontSize(14).Color(Design.Muted).Wrap().Padding(8));
                return ScrollView(options).MaxHeight(280);
            });
            var truncated = Show(() => answer.Value != null && !ToolBool(answer.Value, "complete"), () =>
                Text(PrLabel(key, "pull_requests.meta." + (reviewers ? "reviewers_truncated" : "labels_truncated")))
                    .FontSize(12).Color(Design.Muted).Wrap());
            var footer = Row(SubtleButton(L("settings.cancel"), () => close(false)),
                AccentButton(L("pull_requests.meta.apply"), () => _ = Apply()).Enabled(() => !applying.Value && Changed()))
                .Gap(8).Padding(8, 4).Justify(Justify.End);
            window.Post(() => { if (open) { input.Focus(); _ = Load(); } });
            return Column(input, items, truncated, footer).AlignItems(Align.Stretch).Gap(4);
        }, closeButton: false, compactSheet: true, locked: () => applying.Value, anchor: anchor, popoverWidth: 320, popoverHeading: false);
        open = false;
    }

    private (string Name, string Noun) PrHost(JsonNode key)
    {
        string host = ToolString(key, "host");
        var git = Settings?["source_control"];
        string kind = (string?)(git?["hosts"]?[host]?["kind"] ?? git?["status"]?[host]?["kind"])
            ?? GitKinds.FirstOrDefault(item => GitPublicHost(item) == host) ?? "";
        return (kind is "" or "forgejo" or "gitea" ? host : GitKindName(kind), kind == "gitlab" ? "gitlab" : "github");
    }

    private string PrLabel(JsonNode key, string label)
    {
        var host = PrHost(key);
        return L(label).Replace("%{pr}", L("pull_requests.noun." + host.Noun))
            .Replace("%{number}", ToolString(key, "number")).Replace("%{host_name}", host.Name);
    }

    private IEnumerable<MenuEntry> PrLifecycle(JsonNode key, JsonNode link, JsonNode snapshot, JsonNode state)
    {
        var head = ToolString(state, "head");
        var branch = ToolString(snapshot, "head_branch");
        var target = ToolString(snapshot, "base_branch");
        var status = ToolString(snapshot, "state");
        var caps = state["capabilities"];
        var actions = new List<MenuEntry>();
        MenuEntry Item(string title, Func<Task> act) => MenuFlyoutItem(title, WindowMenuAnchor.Action(window, () => _ = act()));
        var stack = ToolItems(SessionMeta?["pull_requests"])
            .Where(item => ToolString(item, "source") != "dismissed" && ToolString(item["key"], "host") == ToolString(key, "host") &&
                ToolString(item["key"], "repository") == ToolString(key, "repository"))
            .Select(item => item["stack"]?["stack"])
            .FirstOrDefault(s => ToolItems(s?["layers"]).Any(layer => JsonNode.DeepEquals(layer["number"], key["number"])));
        bool single = stack == null && ToolString(link["stack"], "status") == "none";
        if (ViewOnly) return actions;
        if (stack != null)
            actions.Add(Item(L("pull_requests.detail.stack_title"), () => SettingsDialog(L("pull_requests.detail.stack_title"),
                _ => PrStack(key, stack), compactSheet: true)));

        if (ToolBool(state, "can_update"))
        {
            if (ToolBool(prConversation?["permissions"], "update"))
                actions.Add(MenuFlyoutItem(L("pull_requests.compose.edit_title"),
                    WindowMenuAnchor.Action(window, () => StartPrTitle(key, ToolString(snapshot, "title")))));
            if (status == "open")
            {
                if (ToolBool(caps, "draft"))
                {
                    var draft = ToolBool(snapshot, "is_draft");
                    Add(draft ? "ready_for_review" : "convert_to_draft", draft ? "actions.ready" : "actions.draft");
                }
                Add("close", "actions.close_confirm", ToolBool(caps, "reopen") ? "actions.close_desc" : "actions.close_desc_final");
            }
            if (status == "closed" && ToolBool(caps, "reopen")) Add("reopen", "actions.reopen");
        }
        if (status == "merged" && ToolBool(state, "can_merge") && ToolBool(caps, "revert"))
            Add("revert", "actions.revert_confirm", "actions.revert_desc");
        if (single && status == "open" && head.Length > 0)
        {
            if (ToolBool(state, "can_update_branch") && ToolBool(caps, "update_branch") && (long?)state["behind_by"] > 0)
            {
                if (ToolBool(caps, "update_merge"))
                    Add("update_branch", "actions.update_branch", "actions.update_tooltip", new() { ["head"] = head, ["rebase"] = false });
                Add("update_branch", "actions.update_rebase", "actions.rebase_desc", new() { ["head"] = head, ["rebase"] = true });
            }
            if (state["auto_merge"] != null) Add("disable_auto_merge", "actions.disable_auto_merge");
            if (ToolBool(state, "can_merge") && !ToolBool(snapshot, "is_draft") && !ToolBool(state, "queued"))
            {
                bool queue = ToolBool(state, "merge_queue");
                if (queue || ToolString(state, "merge_state") is "clean" or "unstable" or "has_hooks")
                    MergeButton(false, queue ? "merge.add_to_queue" : "actions.merge_now");
                if (!queue && state["auto_merge"] == null && ToolBool(state, "auto_merge_allowed") && ToolBool(caps, "auto_merge"))
                    MergeButton(true, "actions.enable_auto_merge");
            }
        }
        return actions;

        void Add(string type, string labelKey, string? detailKey = null, JsonObject? args = null)
        {
            string Translate(string label) => PrLabel(key, "pull_requests." + label)
                .Replace("%{head}", branch).Replace("%{base}", target);
            string? question = type switch
            {
                "close" => "actions.close_title",
                "revert" => "actions.revert_title",
                "update_branch" when ToolBool(args, "rebase") => "actions.rebase_title",
                _ => null
            };
            string menuLabel = type switch
            {
                "close" => "actions.close_menu",
                "revert" => "actions.revert_menu",
                "update_branch" when ToolBool(args, "rebase") => "actions.update_rebase_menu",
                _ => labelKey
            };
            actions.Add(Item(Translate(menuLabel), async () =>
            {
                var generation = prGeneration;
                if (question != null && !await ConfirmAction(this, conversationScope, Unmounted, L("settings.cancel"),
                        Translate(question), Translate(detailKey!), Translate(labelKey), type == "close")) return;
                if (PrIsCurrent(key, generation))
                    await ApplyPrAction(key, type, args?.DeepClone() as JsonObject);
            }));
        }

        void MergeButton(bool auto, string labelKey)
        {
            var methods = ToolItems(state["merge_methods"]).Select(m => m.ToString()).ToArray();
            if (methods.Length == 0) return;
            actions.Add(Item(L("pull_requests." + labelKey), () => PrMergeDialog(key, snapshot, auto)));
        }
    }

    private Node PrStack(JsonNode key, JsonNode stack)
    {
        string number = ToolString(stack, "number");
        var panel = Column(Text(L("pull_requests.detail.stack_title") + " #" + number)).Gap(4);
        foreach (var layer in ToolItems(stack["layers"]))
            panel.Add(Text($"#{layer["number"]} {layer["head_branch"]} · {layer["state"]}"));
        if (ViewOnly) return panel;
        var active = ToolItems(SessionMeta?["pull_request_operations"]).FirstOrDefault(op =>
            ToolString(op, "stack") == number && ToolString(op, "host") == ToolString(key, "host")
            && ToolString(op, "repository") == ToolString(key, "repository"));
        if (ToolString(active?["kind"], "type") == "rebasing")
        {
            panel.Add(Button(L("pull_requests.stack.stop_rebase"), () =>
            {
                var request = PrTarget(key);
                request["stack"] = stack["number"]!.DeepClone();
                Command("stop_stack_rebase", request);
            }));
            return panel;
        }
        if (ToolString(active?["kind"], "type") == "merging") return panel;
        panel.Add(Wrap(Button(L("pull_requests.stack.merge"), () => ChangePrStack(key, false)),
            Button(L("pull_requests.stack.rebase_menu"), () => ChangePrStack(key, true))).Gap(4));
        return panel;
    }

    private async Task ChangePrStack(JsonNode key, bool rebase)
    {
        var generation = prGeneration;
        var state = await PrRead(key, "stack_state", new() { ["rebase"] = rebase });
        if (!PrIsCurrent(key, generation) || state == null) return;
        var layers = ToolItems(state["layers"]).ToList();
        if (!rebase)
        {
            int target = layers.FindIndex(l => JsonNode.DeepEquals(l["number"], key["number"]));
            if (target < 0) return;
            layers = layers.GetRange(0, target + 1);
        }
        layers.RemoveAll(l => ToolString(l, "state") == "merged");
        var methods = ToolItems(state["merge_methods"]).Select(m => m.ToString()).ToArray();
        if (layers.Count == 0 || layers.Any(l => l["head"] == null || ToolString(l, "state") != "open") ||
            (rebase ? layers.Any(l => ToolString(l, "push") == "denied") || (bool?)state["git_identity"] == false
                : methods.Length == 0 || !ToolBool(state, "can_merge") || layers.Any(l => ToolBool(l, "draft"))))
        {
            Error = L("pull_requests.stack.changed");
            return;
        }
        string title = PrLabel(key, rebase ? "pull_requests.stack.rebase_title" : "pull_requests.stack.merge_title")
            .Replace("%{stack}", ToolString(state, "stack"));
        var form = Column().Gap(4);
        var heads = new JsonArray();
        foreach (var layer in layers)
        {
            form.Add(Text($"#{layer["number"]} {layer["title"]} · {layer["head"]}").Selectable().Wrap());
            heads.Add((JsonNode)new JsonObject { ["number"] = layer["number"]!.DeepClone(), ["head"] = layer["head"]!.DeepClone() });
        }
        var method = new Signal<string>(methods.FirstOrDefault() ?? "");
        if (rebase) form.Add(Text(L("pull_requests.stack.rebase_step_lease")).Wrap());
        else form.Add(ComboBox(() => method.Value, v => method.Value = v, () => methods, v => v,
            v => L("pull_requests.merge.method_" + v)));
        if (!await Form(title, ScrollView(form).Height(260), "pull_requests.meta.apply") || !PrIsCurrent(key, generation)) return;
        var args = new JsonObject { ["stack"] = state["stack"]!.DeepClone(), ["heads"] = heads };
        if (!rebase) args["method"] = method.Value;
        await ApplyPrAction(key, rebase ? "rebase_stack" : "merge_stack", args);
    }
}
