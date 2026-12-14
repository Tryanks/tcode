using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static string? CollaborationProfile(JsonNode? model) => model == null ? null :
        (string?)model["profile_id"] ?? BuiltinProfile((string?)model["provider"] ?? "");

    private static bool SameCollaborationModel(JsonNode? left, JsonNode? right) =>
        left != null && right != null && CollaborationProfile(left) == CollaborationProfile(right)
        && (string?)left["model"] == (string?)right["model"];

    private static Node CollaborationMenu(Func<string> label, MenuEntry[] items) => CollaborationMenu(label, () => items);

    private static Node CollaborationMenu(Func<string> label, Func<MenuEntry[]> items) =>
        Row(Text(label).FontSize(14), Design.Icon("chevron-down", 12).Foreground(Design.Muted)).Gap(8)
            .Padding(10, 0).Height(32).AlignItems(Align.Center).AlignSelf(Align.Start)
            .Border(1, Design.Border).CornerRadius(8).Hover(s => s.Background(Design.Hover))
            .Focusable().Clickable(() => {}).MenuFlyout(items).AccessibleName(label());

    private TextEditorNode CollaborationField(TextEditorNode field, int minimumLines, int maximumLines)
    {
        var result = field.Font(Design.Sans).FontSize(14).LineHeight(20).Padding(10, maximumLines == 1 ? 0 : 8)
            .CornerRadius(8).Border(1, Design.Input).Background(() => window.Theme.Get(Design.Canvas).WithAlpha(1));
        return maximumLines == 1 ? result.Height(32) : result.Wrap(true).MinHeight(minimumLines * 20 + 18).MaxHeight(maximumLines * 20 + 18);
    }

    private async Task EditCollaboration(JsonNode? existing)
    {
        // A click may arrive before the section's initial templates request returns.
        if (RoleTemplates is not JsonObject templates)
        {
            string page = Page, session = SessionId;
            var result = await Query("collaboration_templates").ConfigureAwait(false);
            window.Post(() =>
            {
                if (Unmounted.IsCancellationRequested || !HasHostSettings || page != Page ||
                    page is not ("settings" or "chat") || page == "chat" && session != SessionId) return;
                if (result?["content"] is JsonObject loaded) { RoleTemplates = loaded; _ = EditCollaboration(existing); }
            });
            return;
        }
        await SettingsDialog(L(existing == null ? "collaborations.dialog.new" : "collaborations.dialog.edit"),
            close => CollaborationEditor(existing, templates, close), wide: true);
    }

    // Build the popup menus in the dialog's scope. Hosts can publish settings and replace
    // the initiating row while this editor and its draft are still open.
    private Node CollaborationEditor(JsonNode? existing, JsonObject templates, Action<bool> close)
    {
        IEnumerable<SettingsModel> Models() => AvailableModels().Where(m => m.Acp == null);
        string ModelName(JsonNode? model) => Models().FirstOrDefault(m => SameCollaborationModel(m.ModelRef(), model))?.Name
            ?? (string?)model?["model"] ?? L("collaborations.lead.pick");
        JsonNode? EffortOption(JsonNode member)
        {
            string provider = (string)member["provider"]!;
            var catalog = Providers?["model_catalogs"]?[provider];
            return Entries(Entries(catalog).FirstOrDefault(m => (string?)m["id"] == (string?)member["model"])?["options"])
                .FirstOrDefault(option => (string?)option["role"] == "effort");
        }

        var name = CollaborationField(TextField((string?)existing?["name"] ?? "")
            .Placeholder(L("collaborations.name_placeholder")).AccessibleName(L("collaborations.dialog.name")).ClearButton(false), 1, 1);
        var lead = new Signal<JsonNode?>(existing?["lead"]?.DeepClone());
        string template = (string?)templates["lead"] ?? "";
        var mandate = CollaborationField(TextArea((string?)existing?["lead_mandate"] ?? template)
            .AccessibleName(L("collaborations.lead.title")).Placeholder(L("collaborations.lead.mandate_placeholder")), 3, 8);
        var members = Entries(existing?["members"]).Select(m => m.DeepClone()).ToList();
        var memberRevision = new Signal<int>(0);
        void AddMember(SettingsModel model)
        {
            var member = model.ModelRef();
            if (members.Any(old => SameCollaborationModel(old, member))) return;
            member["id"] = Guid.NewGuid().ToString();
            if (EffortOption(member)?["default_value"] is JsonValue option)
                member["efforts"] = ToStringArray([option.ToString()]);
            members.Add(member);
            memberRevision.Value++;
        }
        bool Taken(SettingsModel model)
        {
            _ = memberRevision.Value;
            return members.Any(old => SameCollaborationModel(old, model.ModelRef()));
        }

        Node Caption(string label, string hint) => Column(Text(L(label)).FontSize(14).LineHeight(20).FontWeight(500),
            Design.WrappedLabel(L(hint)).FontSize(12).LineHeight(16).Color(Design.Muted)).AlignItems(Align.Stretch).Gap(2);
        void LeavePlan(bool save)
        {
            if (save) SavePlan();
            close(false);
        }
        Node Member(JsonNode member)
        {
            var editor = CollaborationField(TextArea(() => (string?)member["mandate"] ?? "", text => member["mandate"] = text)
                .Placeholder(L("collaborations.members.mandate_placeholder")), 2, 8);
            void SetMandate(string text) { member["mandate"] = text; editor.Text = text; }
            var roles = Entries(templates["roles"]).Select(role => (MenuEntry)MenuFlyoutItem((string)role["name"]!,
                () => SetMandate((string)role["mandate"]!))).Append(MenuFlyoutItem(L("collaborations.members.template_none"),
                    () => SetMandate(""))).ToArray();
            var model = Row(Design.Icon(HarnessMark((string)member["provider"]!), 14),
                Text(ModelName(member)).FontSize(12).LineHeight(16).MaxLines(1)).Gap(6).Padding(8, 0, 10, 0)
                .Height(24).CornerRadius(12).Background(Design.Secondary).AlignItems(Align.Center);
            var bar = Row(model).AlignItems(Align.Center).Gap(8);
            if (EffortOption(member) is {} option)
            {
                var options = Entries(option["options"]).Where(o => o["unavailable"] == null).ToArray();
                var held = Entries(member["efforts"]).Select(e => e.ToString()).ToHashSet();
                if (held.Count == 0 && (string?)option["default_value"] is {} fallback) held.Add(fallback);
                var choices = options.Select(o =>
                {
                    string value = (string)o["value"]!;
                    return ToggleMenuFlyoutItem((string)o["label"]!, () => held.Contains(value), on =>
                    {
                        if (on) held.Add(value);
                        else if (held.Count > 1) held.Remove(value);
                        member["efforts"] = ToStringArray(options.Where(opt => held.Contains((string)opt["value"]!))
                            .Select(opt => (string)opt["value"]!));
                        memberRevision.Value++;
                    });
                }).ToArray();
                if (choices.Length != 0)
                    bar.Add(CollaborationMenu(() => L("collaborations.members.effort").Replace("%{levels}",
                        string.Join(", ", options.Where(o => held.Contains((string)o["value"]!)).Select(o => (string)o["label"]!))), choices));
            }
            bar.Add(Spacer().Grow());
            bar.Add(CollaborationMenu(() => L("collaborations.members.template"), roles));
            bar.Add(Design.IconButton("close", L("collaborations.members.remove"), () => { members.Remove(member); memberRevision.Value++; }));
            var guide = Entries(Settings?["model_guides"]).FirstOrDefault(item => SameCollaborationModel(item, member));
            return Column(bar, editor, Row(Text(L("collaborations.guide.label")).FontSize(12).Color(Design.Muted),
                    Text(GuideState(guide)).FontSize(12).Color(string.IsNullOrWhiteSpace((string?)guide?["text"]) ? Design.Muted : Design.Positive),
                    Spacer().Grow(),
                    SubtleButton(L("collaborations.guide.edit"), async () => await EditCollaborationGuide(member, ModelName(member), lead.Value, LeavePlan))))
                .Gap(8).AlignItems(Align.Stretch).Padding(10).Border(1, Design.Border).CornerRadius(10);
        }

        var memberList = Dynamic(() =>
        {
            _ = memberRevision.Value;
            return members.Count == 0 ? Text(L("collaborations.members.none")).FontSize(12).LineHeight(16).Color(Design.Muted)
                .Wrap().Padding(10).Border(1, Design.Border).CornerRadius(8) : Column(members.Select(Member).ToArray()).Gap(8).AlignItems(Align.Stretch);
        });
        var body = Column(
            Column(Text(L("collaborations.dialog.name")).FontSize(14).LineHeight(20).FontWeight(500), name).AlignItems(Align.Stretch).Gap(4),
            Column(Caption("collaborations.lead.title", "collaborations.lead.description"),
                SettingsModelPicker(L("collaborations.lead.pick"), () => lead.Value, model => lead.Value = model.ModelRef()), mandate,
                Row(Design.WrappedLabel(L("collaborations.lead.template_hint")).FontSize(12).LineHeight(16).Color(Design.Muted).Grow(),
                    Row(Text(L("collaborations.lead.template_restore")).FontSize(16)).Height(20).Padding(6, 0)
                        .AlignItems(Align.Center).Focusable().Clickable(() => mandate.Text = template)
                        .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(L("collaborations.lead.template_restore"))).AlignItems(Align.Center))
                .AlignItems(Align.Stretch).Gap(8),
            Column(Row(Caption("collaborations.members.title", "collaborations.members.description").Grow(),
                    SettingsModelPicker(L("collaborations.members.add"), () => null, AddMember, Taken))
                .AlignItems(Align.End).Gap(8), memberList).AlignItems(Align.Stretch).Gap(8)).AlignItems(Align.Stretch).Gap(16);

        var footer = Row().Gap(8).AlignItems(Align.Center);
        if (existing != null) footer.Add(SubtleButton(L("collaborations.remove"), () =>
        {
            PatchSetting("remove_collaboration", new JsonObject { ["id"] = existing["id"]?.DeepClone() });
            close(false);
        }).Foreground(Design.Negative));
        footer.Add(Spacer().Grow());
        footer.Add(AlertButton(L("settings.cancel"), () => close(false)));
        footer.Add(AlertButton(L(existing == null ? "collaborations.dialog.create" : "collaborations.dialog.save"),
            () => { SavePlan(); close(true); }, primary: true).Enabled(() => lead.Value != null)
            .Opacity(() => lead.Value == null ? .5f : 1f));
        return Column(ScrollView(body).MaxHeight(Math.Max(140, window.Size.Height * .9f - 122)), footer)
            .AlignItems(Align.Stretch).Gap(12);

        void SavePlan()
        {
            if (lead.Value == null) return;
            JsonObject updated = existing?.DeepClone().AsObject() ?? new JsonObject { ["id"] = Guid.NewGuid().ToString() };
            updated["name"] = OptionalValue(name.Text) ?? L("collaborations.new_name");
            updated["lead"] = lead.Value.DeepClone();
            updated["lead_mandate"] = mandate.Text.Trim();
            updated["members"] = new JsonArray(members.Select(m => m.DeepClone()).ToArray());
            PatchSetting("save_collaboration", updated);
        }
    }

    private sealed record GuideModel(string Provider, string? Profile, string Model, string Name);

    private GuideModel[] GuideModels()
    {
        _ = SettingsRevision;
        var collaborations = Entries(Settings?["collaborations"]).ToArray();
        var stored = Entries(Settings?["model_guides"]);
        var available = AvailableModels().ToArray();
        return collaborations.SelectMany(c => Entries(c["members"])).Concat(stored)
            .DistinctBy(m => (CollaborationProfile(m), (string?)m["model"]))
            .Select(m =>
            {
                string name = available.FirstOrDefault(item => SameCollaborationModel(item.ModelRef(), m))?.Name ?? (string)m["model"]!;
                return new GuideModel((string)m["provider"]!, (string?)m["profile_id"], (string)m["model"]!, name);
            }).ToArray();
    }

    private Node CollaborationGuides()
    {
        // Retain each row while the host acknowledges typing or sends unrelated
        // provider updates. Only its badge and actions depend on the saved guide.
        var rows = For(GuideModels, item => (item.Provider, item.Profile, item.Model), item =>
        {
            var model = new JsonObject { ["provider"] = item.Provider, ["profile_id"] = item.Profile, ["model"] = item.Model };
            JsonNode? Lead() => Entries(Settings?["collaborations"]).FirstOrDefault(c =>
                Entries(c["members"]).Any(m => SameCollaborationModel(m, model)))?["lead"];
            var actions = Dynamic(() =>
            {
                _ = SettingsRevision;
                var guide = Entries(Settings?["model_guides"]).FirstOrDefault(g => SameCollaborationModel(g, model));
                var group = Row(Text(GuideState(guide)).FontSize(12).Color(Design.Muted)).AlignItems(Align.Center).Gap(8);
                if (guide?["thread_id"] is JsonValue thread)
                    group.Add(Design.IconButton("external-link", L("collaborations.guide.open_thread"), () => SelectSession(thread.ToString())));
                if (Lead() is { } lead && string.IsNullOrWhiteSpace((string?)guide?["text"]))
                    group.Add(SubtleButton(L("collaborations.guide.research"),
                        async () => await ResearchCollaborationGuide(model, item.Name, lead, null)));
                return group;
            });
            return Row(Design.Icon(HarnessMark(item.Provider), 16), Text(item.Name).FontSize(14).Grow(), actions,
                    Design.Icon("chevron-right", 14).Foreground(Design.Muted))
                .AlignItems(Align.Center).Gap(8).Padding(12).Hover(style => style.Background(Design.Hover))
                .Clickable(() => _ = EditCollaborationGuide(model, item.Name, Lead()))
                .AccessibleName(L("collaborations.guide.dialog").Replace("%{model}", item.Name));
        });
        return Column(rows, Show(() =>
        {
            _ = SettingsRevision;
            return !Entries(Settings?["model_guides"]).Any() &&
                !Entries(Settings?["collaborations"]).Any(c => Entries(c["members"]).Any());
        }, () => SettingsEmptyRow(L("collaborations.guide.empty")))).AlignItems(Align.Stretch);
    }

    private string GuideState(JsonNode? guide) =>
        string.IsNullOrWhiteSpace((string?)guide?["text"]) ? L("collaborations.guide.none")
        : guide?["researched_at"] is JsonValue date
        ? L("collaborations.guide.researched").Replace("%{ago}", TimeLabel(date.GetValue<long>()))
        : L("collaborations.guide.written");

    private async Task ResearchCollaborationGuide(JsonNode model, string name, JsonNode lead, Action? close)
    {
        string provider = (string)model["provider"]!;
        string account = (string?)Settings?["profiles"]?[CollaborationProfile(model)!]?["display_name"] ?? ProviderTitle(provider);
        string modelId = (string)model["model"]!;
        var reference = new JsonObject { ["provider"] = provider, ["profile_id"] = model["profile_id"]?.DeepClone(), ["model"] = modelId };
        var result = await SendCommand("research_model", new() { ["model"] = reference, ["lead"] = lead.DeepClone() }).ConfigureAwait(false);
        window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested || (string?)result?["content"] is not { Length: > 0 } thread) return;
            using var source = typeof(Workspace).Assembly.GetManifestResourceStream("Tcode.CollaborationResearch")!;
            using var reader = new StreamReader(source);
            string prompt = System.Text.RegularExpressions.Regex.Replace(reader.ReadToEnd().TrimEnd(),
                @"\{(model_name|model_id|harness|account)\}", part => part.Groups[1].Value switch
                {
                    "model_name" => name, "model_id" => modelId, "harness" => ProviderTitle(provider), _ => account
                });
            close?.Invoke();
            SelectSession(thread);
            if (!messageDrafts.TryGetValue((HostId, thread), out var draft))
                messageDrafts[(HostId, thread)] = draft = new MessageDraft();
            draft.Text.Value = prompt;
            Command("set_draft_text", new() { ["session_id"] = thread, ["text"] = prompt });
        });
    }

    private Task EditCollaborationGuide(JsonNode model, string name, JsonNode? lead = null, Action<bool>? leave = null) =>
        SettingsDialog(L("collaborations.guide.dialog").Replace("%{model}", name), close =>
        {
            JsonNode? Stored() => Entries(Settings?["model_guides"]).FirstOrDefault(g => SameCollaborationModel(g, model));
            var draft = new Signal<string>((string?)Stored()?["text"] ?? "");
            var area = CollaborationField(TextArea(() => draft.Value, value =>
            {
                if (draft.Value == value) return;
                draft.Value = value;
                var guide = Stored()?.DeepClone().AsObject() ?? new JsonObject
                {
                    ["provider"] = model["provider"]?.DeepClone(), ["profile_id"] = model["profile_id"]?.DeepClone(),
                    ["model"] = model["model"]?.DeepClone()
                };
                guide["text"] = value;
                PatchSetting("model_guide", guide);
            }).Placeholder(L("collaborations.guide.placeholder")), 6, 16);
            Effect.Start(() =>
            {
                _ = SettingsRevision;
                if (!area.IsFocused) draft.Value = (string?)Stored()?["text"] ?? "";
            });
            var state = Dynamic(() =>
            {
                _ = SettingsRevision;
                var guide = Stored();
                var row = Row(Text(GuideState(guide)).FontSize(12).LineHeight(16)
                    .Color(string.IsNullOrWhiteSpace((string?)guide?["text"]) ? Design.Muted : Design.SuccessFill))
                    .AlignItems(Align.Center).Gap(8);
                if (guide?["thread_id"] is JsonValue thread)
                {
                    row.Add(Spacer().Grow());
                    row.Add(SubtleButton(L("collaborations.guide.open_thread"), () =>
                    {
                        close(false);
                        leave?.Invoke(false);
                        SelectSession(thread.ToString());
                    }));
                }
                return row;
            });
            var footer = Row().Gap(8).AlignItems(Align.Center);
            if (lead != null)
            {
                string ResearchLabel() => L(string.IsNullOrWhiteSpace(draft.Value)
                    ? "collaborations.guide.research" : "collaborations.guide.research_again");
                footer.Add(Row(Design.Icon("sparkles", 16), Text(ResearchLabel).FontSize(16).LineHeight(24))
                    .Height(32).Gap(6).Padding(12, 0).AlignItems(Align.Center).CornerRadius(10).Border(1, Design.Input)
                    .Foreground(Design.Ink).Hover(s => s.Background(Design.Hover)).Focusable()
                    .Role(Fuju.Accessibility.SemanticRole.Button)
                    .Clickable(async ct => await ResearchCollaborationGuide(model, name, lead, () =>
                    {
                        close(true);
                        leave?.Invoke(true);
                    })));
                string on = AvailableModels().FirstOrDefault(m => SameCollaborationModel(m.ModelRef(), lead))?.Name
                    ?? (string?)lead["model"] ?? "";
                footer.Add(Design.WrappedLabel(L("collaborations.guide.on_lead").Replace("%{model}", on))
                    .FontSize(12).LineHeight(16).Color(Design.Muted).Grow());
            }
            else footer.Add(Spacer().Grow());
            footer.Add(AlertButton(L("collaborations.guide.done"), () => close(true), primary: true));
            return Column(Column(Design.WrappedLabel(L("collaborations.guide.hint")).FontSize(12).LineHeight(16)
                        .Color(Design.Muted), area, state).AlignItems(Align.Stretch).Gap(8), footer)
                .AlignItems(Align.Stretch).Gap(16);
        }, wide: true);
}
