using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private string acpName = "", acpBinary = "", acpArguments = "";
    private readonly Signal<bool> acpArgumentsInvalid = new(false);

    private async Task OpenMarketplace()
    {
        if (ShowRegistry) return;
        ShowRegistry = true;
        Command("refresh_acp_registry");
        var lifetime = Unmounted;
        await SettingsDialog(L("providers.acp.add_agent"), done =>
        {
            var custom = new Signal<bool>(false);
            return Column(Dynamic(() => custom.Value
                    ? AcpCustomForm(() => custom.Value = false, done)
                    : AcpCatalog(() => custom.Value = true)).Grow())
                .AlignItems(Align.Stretch).Height(Math.Min(456, Math.Max(120, window.Size.Height - 118)));
        }, wide: true).ConfigureAwait(false);
        if (!lifetime.IsCancellationRequested)
            window.Post(() => { if (!lifetime.IsCancellationRequested) ShowRegistry = false; });
    }

    private TextEditorNode AcpInput(Func<string> get, Action<string> set, string placeholder) =>
        TextField(get, set).Placeholder(placeholder).AccessibleName(placeholder).ClearButton(false)
            .FontSize(14).LineHeight(20).Height(32).Padding(10, 0).CornerRadius(8).Border(1, Design.Input)
            .Background(window.Theme.Get(Design.Canvas).WithAlpha(1))
            .Focused(s => s.Border(1, window.Theme.Get(Design.Ink).WithAlpha(.22f))
                .Background(window.Theme.Get(Design.Canvas).WithAlpha(1)));

    private static Node AcpButton(string label, Action select, string? icon = null, bool primary = false, bool small = false)
    {
        var row = Row().AlignItems(Align.Center).Justify(Justify.Center).Gap(6).Padding(small ? 8 : 10, 0)
            .Height(small ? 20 : 26).CornerRadius(8).Focusable().Role(SemanticRole.Button)
            .AccessibleName(label).Clickable(select);
        if (icon != null) row.Add(Design.Icon(icon, small ? 12 : 14));
        row.Add(Text(label).FontSize(14).LineHeight(20).MaxLines(1));
        return primary ? row.Background(Design.Blue).Foreground(Color.White) :
            row.Foreground(Design.Ink).Hover(s => s.Background(Design.Hover));
    }

    private Node AcpCatalog(Action openCustom)
    {
        Node Listing()
        {
            _ = SettingsRevision;
            string query = RegistrySearch.Trim();
            string? error = (string?)Providers?["acp_registry_error"];
            bool loaded = (bool?)Providers?["acp_registry_loaded"] == true;
            var all = Entries(Providers?["acp_marketplace_items"]).ToArray();
            var items = all.Where(item => new[] { "name", "id", "description" }.Any(key =>
                Field(item, key).Contains(query, StringComparison.OrdinalIgnoreCase))).ToArray();
            string? notice = ViewOnly || (string?)Scope?["type"] != "full" ? L("providers.acp.owner_only") : !loaded ? error ?? L("providers.acp.loading") :
                all.Length == 0 ? L("providers.acp.empty") : items.Length == 0 ? L("providers.acp.no_matches") : null;
            var rows = Column().AlignItems(Align.Stretch);
            var listing = Column().AlignItems(Align.Stretch).Gap(12).Grow();
            if (error != null && notice == null)
                listing.Add(Text(error).FontSize(12).LineHeight(16).Color(Design.Negative).Wrap());
            if (notice != null)
                rows.Add(Text(notice).FontSize(12).LineHeight(16).Color(notice == error ? Design.Negative : Design.Muted).Wrap().Padding(12, 16));
            else
                foreach (var item in items)
                    rows.Add(AcpMarketplaceRow(item, L, (action, id) => Command(action, new() { ["id"] = id })));
            listing.Add(ScrollView(rows).Grow().Background(Design.Secondary).CornerRadius(10).Clip());
            return listing;
        }
        return Column(AcpInput(() => RegistrySearch, value => RegistrySearch = value, L("providers.acp.search")),
            Dynamic(Listing).Grow(), AcpButton(L("providers.acp.custom"), openCustom, "plus").AlignSelf(Align.Start))
            .AlignItems(Align.Stretch).Gap(12).Grow();
    }

    private Node AcpCustomForm(Action back, Action<bool> done)
    {
        void Save()
        {
            if (string.IsNullOrWhiteSpace(acpName) || string.IsNullOrWhiteSpace(acpBinary)) return;
            var arguments = ParseAcpArguments(acpArguments);
            acpArgumentsInvalid.Value = arguments == null;
            if (arguments == null) return;
            Command("add_custom_acp_agent", new() { ["name"] = acpName, ["command"] = acpBinary, ["args"] = arguments });
            done(true);
        }
        return Column(AcpButton(L("settings.back"), back, "arrow-left", small: true),
            Text(L("providers.acp.custom")).FontSize(16).LineHeight(24).FontWeight(500).Color(Design.Ink),
            Text(L("providers.acp.custom_help")).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap(),
            AcpInput(() => acpName, value => acpName = value, L("providers.acp.name_placeholder")),
            AcpInput(() => acpBinary, value => acpBinary = value, "node"),
            AcpInput(() => acpArguments, value => acpArguments = value, "/path/to/agent.js --acp"),
            Show(() => acpArgumentsInvalid.Value, () => Text(L("providers.acp.args_unreadable")
                .Replace("%{error}", "missing closing quote")).FontSize(12).LineHeight(16).Color(Design.Negative).Wrap()),
            Row(AcpButton(L("settings.cancel"), () => done(false), small: true),
                AcpButton(L("providers.acp.add"), Save, primary: true, small: true)).Justify(Justify.End).Gap(8))
            .AlignItems(Align.Stretch).Gap(12);
    }

    internal static Node AcpMarketplaceRow(JsonNode item, Func<string, string> label, Action<string, string> send)
    {
        string id = Field(item, "id"), name = Field(item, "name"), version = Field(item, "version");
        bool installed = (bool?)item["installed"] == true, installing = (bool?)item["installing"] == true;
        var title = Row(Text(name.Length == 0 ? id : name).FontSize(16).LineHeight(24).FontWeight(500).Color(Design.Ink).MaxLines(1))
            .AlignItems(Align.Center).Gap(8);
        if (version.Length > 0)
            title.Add(Text("v" + version.TrimStart('v')).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted));
        Node status;
        if (installing || (!installed && (bool?)item["supported"] == true))
        {
            string caption = label(installing ? "providers.acp.cancel_install" : "providers.acp.install");
            status = AcpButton(caption, () => send(installing ? "cancel_acp_install" : "install_acp_agent", id), small: true)
                .Border(1, Design.Input);
        }
        else
        {
            string caption = label(installed ? "providers.acp.installed" : "providers.acp.unsupported");
            var tone = installed ? Design.Positive : Design.Muted;
            var chip = Text(caption).FontSize(12).LineHeight(16).Color(tone).Padding(8, 1).CornerRadius(6);
            status = installed ? chip.Background(() => AppWindow.Current.Theme.Get(Design.Positive).WithAlpha(.12f)) : chip.Background(Design.Secondary);
        }
        return Row(Design.Icon("box", 16).Foreground(Design.Muted),
                Column(title, Text(Field(item, "description")).Color(Design.Muted).FontSize(12).LineHeight(16).Wrap())
                    .AlignItems(Align.Stretch).Gap(2).Grow().MinWidth(0), status)
            .AlignItems(Align.Start).Gap(12).Padding(12, 10).MinHeight(44).Hover(s => s.Background(Design.Hover));
    }

    // ACP uses tcode_core::settings::split_args on all platforms. Values are passed as argv;
    // quoting and whitespace delimit words without evaluating variables or commands.
    internal static JsonArray? ParseAcpArguments(string input)
    {
        var words = new JsonArray();
        var word = new StringBuilder();
        char quote = '\0';
        bool started = false;
        for (int i = 0; i < input.Length; i++)
        {
            char c = input[i];
            if (quote == '\0' && c is ' ' or '\t' or '\n')
            {
                if (started) { words.Add((JsonNode?)JsonValue.Create(word.ToString())); word.Clear(); started = false; }
                continue;
            }
            if (!started && c == '#')
            {
                int next = input.IndexOf('\n', i);
                if (next < 0) break;
                i = next;
                continue;
            }
            if (c == '\\' && quote != '\'' && i + 1 < input.Length)
            {
                char next = input[i + 1];
                if (quote == '\0' || next is '\\' or '"' or '$' or '`' or '\n')
                {
                    i++;
                    if (next == '\n') continue;
                    word.Append(next);
                    started = true;
                    continue;
                }
            }
            started = true;
            if (quote == '\0' && c is '\'' or '"') quote = c;
            else if (quote != '\0' && c == quote) quote = '\0';
            else word.Append(c);
        }
        if (quote != '\0') return null;
        if (started) words.Add((JsonNode?)JsonValue.Create(word.ToString()));
        return words;
    }
}
