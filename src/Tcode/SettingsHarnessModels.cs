using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node HarnessModels(string kind, string id)
    {
        bool builtin = id == BuiltinProfile(kind);
        JsonNode? Profile() => builtin ? Settings?["providers"]?[ProviderKey(kind)] : Settings?["profiles"]?[id];
        var more = new Signal<bool>(false);
        var error = new Signal<string>("");
        var add = HarnessInput("", L("providers.harness.model_id"), L("providers.harness.model_id"), _ => {});
        void Add()
        {
            string model = add.Text.Trim();
            var custom = Entries(Profile()?["custom_models"]).Select(m => m.ToString()).ToArray();
            error.Value = model.Length == 0 ? L("providers.models.err_empty")
                : Entries(ModelCatalog(kind, id)).Any(item => Field(item, "id") == model) ? L("providers.models.err_builtin")
                : custom.Contains(model) ? L("providers.models.err_saved") : "";
            if (error.Value.Length != 0) return;
            ProfilePatch(id, "set_custom_models", ToStringArray(custom.Append(model)));
            add.Text = "";
        }
        var models = HarnessLive(() => [ModelCatalog(kind, id), Settings?["favorite_models"], Profile()?["custom_models"], Profile()?["hidden_models"]],
            () => HarnessModelRows(kind, id, Profile(), more));
        var form = Row(add.Grow(), HarnessButton(L("providers.models.add"), Add, "plus", outlined: true))
            .Padding(12, 10).Gap(8).AlignItems(Align.Center);
        var refresh = builtin ? null : Design.IconButton("rotate-ccw", L("providers.refresh"), () => RefreshModels(kind, id), 14,
            Design.Compact ? 44 : 24).Enabled(() => { _ = SettingsRevision; return (bool?)Profile()?["enabled"] != false; });
        return Column(HarnessGroup(L("providers.models.title"), [models, form], refresh), Dynamic(() =>
        {
            _ = SettingsRevision;
            return CatalogMessage(kind, id) is { } message
                ? SettingsDetailText(message).Wrap().MaxLines(3).ToolTip(message) : Spacer().Height(0);
        }), Dynamic(() => error.Value.Length == 0 ? Spacer().Height(0) : SettingsDetailText(error.Value).Color(Design.Negative))).AlignItems(Align.Stretch);
    }

    private Node HarnessModelRows(string kind, string id, JsonNode? profile, Signal<bool> more)
    {
        var catalog = Entries(ModelCatalog(kind, id)).Where(model => Field(model, "id").Length > 0)
            .DistinctBy(model => Field(model, "id")).ToDictionary(model => Field(model, "id"));
        var custom = Entries(profile?["custom_models"]).Select(m => m.ToString()).ToArray();
        var hidden = Entries(profile?["hidden_models"]).Select(m => m.ToString()).ToArray();
        var modelIds = catalog.Keys.Concat(custom).Distinct().ToArray();
        void SetShown(string model, bool shown)
        {
            if (IsLocalHost)
                ProfilePatch(id, "set_model_shown", new JsonObject { ["model"] = model, ["shown"] = shown });
            else
                ProfilePatch(id, "set_hidden_models", ToStringArray(shown ? hidden.Where(m => m != model) : hidden.Append(model)));
        }
        Node Model(string model)
        {
            var info = catalog.GetValueOrDefault(model);
            var title = Row(SettingsBodyText((string?)info?["display_name"] ?? model)).Grow().Gap(6).AlignItems(Align.Center).Clip();
            var capabilities = Entries(info?["options"]).Select(option => Field(option, "role") switch
            {
                "speed" => "providers.models.cap_fast",
                "thinking" => "providers.models.cap_thinking",
                "effort" => "providers.models.cap_reasoning",
                _ => null
            }).OfType<string>().Distinct().Select(L).ToArray();
            if (capabilities.Length > 0)
                title.Add(Design.Icon("info", 14).Foreground(Design.Muted).ToolTip(string.Join(" · ", capabilities)));
            bool isCustom = custom.Contains(model);
            if (isCustom) title.Add(SettingsDetailText(L("providers.models.custom")).Padding(4, 0).Background(Design.Secondary).CornerRadius(4));
            var row = Row(title).MinHeight(44).Gap(8).Padding(12, 10).AlignItems(Align.Center);
            if (isCustom) row.Add(Design.IconButton("x", L("providers.models.remove"), () =>
            {
                ProfilePatch(id, "set_custom_models", ToStringArray(custom.Where(m => m != model)));
                if (hidden.Contains(model)) SetShown(model, true);
            }, 12, 20));
            bool favorite = Entries(Settings?["favorite_models"]).Any(f => f is JsonObject && Field(f, "model") == model &&
                Field(f, "provider") == kind && (Field(f, "profile_id") == id || id == BuiltinProfile(kind) && Field(f, "profile_id").Length == 0));
            row.Add(Design.IconButton(favorite ? "star-fill" : "star", L(favorite ? "providers.models.unfavorite" : "providers.models.favorite"),
                () => Command("toggle_favorite_model", new() { ["provider"] = kind, ["profile_id"] = id, ["model"] = model }), 12, 20));
            row.Add(SettingToggle("providers.harness.show_in_picker", () => !hidden.Contains(model), shown => SetShown(model, shown)));
            return row;
        }
        return Dynamic(() =>
        {
            bool folded = !more.Value && modelIds.Length > 6;
            var rows = Column().AlignItems(Align.Stretch);
            foreach (var model in folded ? modelIds.Take(5) : modelIds)
            {
                if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
                rows.Add(Model(model));
            }
            if (folded)
            {
                rows.Add(SettingsDivider());
                rows.Add(HarnessButton(L("providers.harness.more_models").Replace("%{count}", (modelIds.Length - 5).ToString()),
                    () => more.Value = true, "chevron-down").Height(24));
            }
            return rows;
        });
    }

    private Node HarnessCreate(string kind, JsonNode harness, bool endpoint, Action<string> select, Action back)
    {
        var presets = Entries(harness["endpoint"]?["presets"]).ToArray();
        var index = new Signal<int>(endpoint && presets.Length > 0 ? 0 : -1);
        var inherit = new Signal<bool>(!endpoint);
        var pending = new Signal<bool>(false);
        var error = new Signal<string>("");
        TextEditorNode Input(string key, string hint = "", bool secret = false) => HarnessInput("", hint, L(key), _ => {}, secret);
        var name = Input("providers.harness.name", endpoint ? "" :
            L("providers.account.name_hint").Replace("%{provider}", ProviderTitle(kind)));
        var address = Input("providers.third_party.base_url");
        var model = Input("providers.third_party.model");
        var key = Input("providers.third_party.key", L("providers.third_party.key_hint"), true);
        void Preset(int next)
        {
            index.Value = next;
            var preset = next >= 0 ? presets[next] : null;
            name.Text = (string?)preset?["name"] ?? "";
            address.Text = (string?)preset?["base_url"] ?? "";
            model.Text = (string?)preset?["model"] ?? "";
            key.Text = "";
        }
        async Task Create()
        {
            if (pending.Value) return;
            string title = name.Text.Trim();
            if (endpoint && (address.Text.Trim().Length == 0 || key.Text.Trim().Length == 0))
            { error.Value = L("providers.harness.endpoint_required"); return; }
            if (!endpoint && title.Length == 0) return;
            var payload = new JsonObject { ["provider"] = kind, ["name"] = title, ["inherit_config"] = inherit.Value };
            if (endpoint)
            {
                payload["base_url"] = address.Text.Trim();
                payload["model"] = OptionalValue(model.Text);
                payload["api_key"] = key.Text.Trim();
            }
            pending.Value = true;
            error.Value = "";
            var reply = await SendCommand(endpoint ? "create_third_party_profile" : "create_account_profile", payload).ConfigureAwait(false);
            window.Post(() =>
            {
                pending.Value = false;
                if (reply == null) { error.Value = Error.Length == 0 ? L("providers.account.create_failed") : Error; return; }
                if (endpoint) { back(); return; }
                if ((string?)reply["content"] is not { Length: > 0 } profile) { error.Value = L("providers.account.create_failed"); return; }
                select(profile);
                _ = HarnessLogin(kind, profile, title, false);
            });
        }
        var form = Column().AlignItems(Align.Stretch).Gap(12);
        if (endpoint)
        {
            Preset(index.Value);
            form.Add(Dynamic(() =>
            {
                var tabs = Row().AlignItems(Align.Center).Gap(4);
                for (int i = 0; i <= presets.Length; i++)
                {
                    int choice = i == presets.Length ? -1 : i;
                    var tab = HarnessButton(choice < 0 ? L("providers.harness.custom") : Field(presets[choice], "name"), () => Preset(choice));
                    if (index.Value == choice) tab.Background(Design.Secondary);
                    tabs.Add(tab);
                }
                return tabs;
            }));
            form.Add(Dynamic(() => HarnessSecondary(index.Value >= 0 ?
                L("providers.harness.preset_help").Replace("%{name}", Field(presets[index.Value], "name")) : L("providers.third_party.custom_help"))));
        }
        else form.Add(HarnessSecondary(L("providers.harness.add_account_help")));
        var fields = Column().AlignItems(Align.Stretch);
        void Add(Node row) { if (!fields.Children.IsEmpty) fields.Add(SettingsDivider()); fields.Add(row); }
        Add(HarnessRow(L("providers.harness.name"), null, name));
        if (endpoint)
        {
            Add(HarnessRow(L("providers.third_party.base_url"), null, address));
            Add(HarnessRow(L("providers.third_party.model"), null, model));
            Add(HarnessRow(L("providers.third_party.key"), null, key));
        }
        Add(SettingToggle("providers.inherit_config", () => inherit.Value, v => inherit.Value = v, includeLabel: true));
        form.Add(SettingsCard(fields));
        form.Add(Dynamic(() =>
        {
            var footer = Column().AlignItems(Align.Stretch).Gap(12);
            if (error.Value.Length != 0) footer.Add(HarnessSecondary(error.Value).Color(Design.Negative));
            footer.Add(HarnessPrimary(L(endpoint ? "providers.harness.add" : "providers.login.sign_in"), () => _ = Create(), small: true)
                .Enabled(() => !pending.Value).AlignSelf(Align.End));
            return footer;
        }));
        return form;
    }
}
