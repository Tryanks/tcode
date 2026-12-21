using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node AcpHarnessOverview(string id, JsonNode harness, Action close)
    {
        var agent = Settings?["acp_agents"]?[id];
        var sections = Column().AlignItems(Align.Stretch).Gap(24);
        if (agent == null) return sections;
        string name = (string?)agent["name"] ?? id;
        var banners = Column().Gap(8).AlignItems(Align.Stretch);
        Node NoticeText(string text) => Design.WrappedLabel(text).FontSize(14).LineHeight(20);
        if ((string?)harness["registry_update"] is { Length: > 0 } latest)
            banners.Add(HarnessNotice(window.Theme.Get(Design.InfoFill),
                NoticeText(L("providers.harness.registry_update").Replace("%{version}", latest)),
                HarnessPrimary(L("providers.update_now"), () => Command("install_acp_agent", new() { ["id"] = id }))
                    .Enabled(() => !Entries(Providers?["acp_installing"]).Any(n => n.ToString() == id))));
        if ((bool?)agent["enabled"] == false)
            banners.Add(HarnessNotice(window.Theme.Get(Design.WarningFill), NoticeText(L("providers.harness.disabled")),
                HarnessButton(L("providers.harness.enable"), () =>
                    Command("update_acp_agent", new() { ["id"] = id, ["patch"] = new JsonObject { ["kind"] = "set_enabled", ["enabled"] = true } }),
                    outlined: true, textSize: 16).Background(Design.Canvas)));
        if (!banners.Children.IsEmpty) sections.Add(banners);
        var rows = new List<Node>();
        if ((bool?)harness["launch_args"] == true)
            rows.Add(HarnessRow(L("providers.launch_args"), null, HarnessInput((string?)agent["launch_args"] ?? "", "", L("providers.launch_args"),
                args => Command("update_acp_agent", new() { ["id"] = id, ["patch"] = new JsonObject
                    { ["kind"] = "set_launch_args", ["launch_args"] = OptionalValue(args) } }))));
        rows.Add(EnvironmentEditor(id, "acp", true, false).Padding(12, 10));
        sections.Add(HarnessGroup(L("providers.harness.run"), rows));
        sections.Add(HarnessLive(() => [ModelCatalog("acp", acp: id), Settings?["acp_agents"]?[id]?["hidden_models"]], () =>
        {
            var models = new List<Node>();
            foreach (var item in Entries(ModelCatalog("acp", acp: id)))
            {
                string model = Field(item, "id");
                if (model.Length == 0) continue;
                models.Add(HarnessRow(OptionalValue(Field(item, "display_name")) ?? model, null,
                    SettingToggle("providers.harness.show_in_picker",
                        () => !Entries(Settings?["acp_agents"]?[id]?["hidden_models"]).Any(m => m.ToString() == model),
                        shown => Command("update_acp_agent", new() { ["id"] = id, ["patch"] = new JsonObject
                            { ["kind"] = "set_model_shown", ["model"] = model, ["shown"] = shown } }))));
            }
            return models.Count == 0 ? Column() : HarnessGroup(L("providers.models.title"), models);
        }));
        if ((bool?)harness["mcp_servers"] != true)
            sections.Add(HarnessGroup(L("providers.harness.integrations"), [Column(SettingsBodyText(L("providers.harness.mcp")),
                SettingsDetailText(L("providers.mcp_unavailable"))).AlignItems(Align.Stretch).Gap(2).Padding(12, 10)]));
        string title = L("providers.harness.remove_title").Replace("%{name}", name);
        sections.Add(HarnessDangerRow(title, L("providers.harness.remove_body"), L("providers.harness.remove"), () =>
            _ = ConfirmSetting(title, L("providers.harness.remove_body"), "providers.acp.remove", () =>
                { Command("remove_acp_agent", new() { ["id"] = id }); close(); }, danger: true)));
        return sections;
    }
}
