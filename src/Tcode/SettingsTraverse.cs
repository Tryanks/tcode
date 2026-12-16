using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private JsonArray? TraverseSources() => ReadSetting("traverse.sources")?.DeepClone() as JsonArray;

    private static string TraverseKey(string? url)
        => Uri.TryCreate(url, UriKind.Absolute, out var uri) ? uri.AbsoluteUri : url ?? "official";

    private static JsonNode? TraverseEntry(JsonArray sources, string? url) =>
        Entries(sources).FirstOrDefault(source => (string?)source["url"] == url);

    private void ChangeTraverse(string? url, bool? enabled)
    {
        if (TraverseSources() is not { } sources || TraverseEntry(sources, url) is not { } entry) return;
        if (enabled is bool on) entry["enabled"] = on;
        else sources.Remove(entry);
        PatchSetting("traverse", new JsonObject { ["sources"] = sources });
    }

    private string? SaveTraverse(string value, string? editing = null)
    {
        if (!Uri.TryCreate(value.Trim(), UriKind.Absolute, out var uri) || uri.Scheme is not ("https" or "http")
            || uri.Host.Length == 0 || uri.UserInfo.Length != 0 || uri.Fragment.Length != 0 || uri.Query.Length != 0)
            return L("remote.traverse.invalid_url");
        if (TraverseSources() is not { } sources) return L("composer.loading");
        if (Entries(sources).Any(source => (string?)source["url"] is string other && other != editing &&
            TraverseKey(other) == uri.AbsoluteUri)) return L("remote.traverse.duplicate");
        if (editing == null)
            sources.Add((JsonNode)new JsonObject { ["kind"] = "custom", ["url"] = uri.AbsoluteUri, ["enabled"] = true });
        else if (TraverseEntry(sources, editing) is { } original) original["url"] = uri.AbsoluteUri;
        else return L("remote.traverse.removed");
        PatchSetting("traverse", new JsonObject { ["sources"] = sources });
        return null;
    }

    private async Task EditTraverse(string url)
    {
        var title = L("remote.traverse.edit");
        await SettingsDialog(title, done =>
        {
            var error = new Signal<string>("");
            var input = TextField(url).AccessibleName(title);
            void Save()
            {
                if (SaveTraverse(input.Text, url) is { } message) error.Value = message;
                else done(true);
            }
            input.OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; Save(); } });
            window.Post(() => input.Focus());
            return Column(input, SettingsDetailText(L("remote.traverse.url_description")),
                Text(() => error.Value).Wrap().Color(Design.Negative).Visible(() => error.Value.Length > 0),
                Row(AlertButton(L("settings.cancel"), () => done(false)), AlertButton(L("remote.traverse.save"), Save, primary: true))
                    .Justify(Justify.End).Gap(8)).AlignItems(Align.Stretch).Gap(12);
        });
    }

    private Node TraverseSettings() => Show(() => ReadSetting("traverse.sources") is JsonArray,
        LoadedTraverseSettings, () => SettingsBodyText(L("composer.loading")));

    private Node LoadedTraverseSettings()
    {
        var expanded = new Signal<HashSet<string>>([]);
        var error = new Signal<string>("");
        var add = TextField().Placeholder(L("remote.traverse.url_placeholder")).AccessibleName(L("remote.traverse.add_title"));
        void Insert()
        {
            error.Value = SaveTraverse(add.Text) ?? "";
            if (error.Value.Length == 0) add.Text = "";
        }
        add.OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; Insert(); } });
        return Column(SettingsCaption(L("remote.traverse.section")),
            Column(For(TraverseRows, row => row, row => TraverseRow(row, expanded))).AlignItems(Align.Stretch).Gap(6),
            SettingPanel(Column(SettingsBodyText(L("remote.traverse.add_title")),
                SettingsDetailText(L("remote.traverse.url_description")),
                Row(add.Grow(), Button(L("remote.traverse.add"), Insert).FontSize(14)).AlignItems(Align.Center).Gap(8),
                Text(() => error.Value).Wrap().Color(Design.Negative).Visible(() => error.Value.Length > 0))
                .AlignItems(Align.Stretch).Gap(6)),
            SettingFootnote(L("remote.traverse.description"))).AlignItems(Align.Stretch).Gap(8);
    }

    private JsonNode? TraverseStatus(string key)
    {
        _ = SettingsRevision;
        return Entries(Hosting?["traverse"]).FirstOrDefault(item => TraverseKey(Field(item, "source")) == key);
    }

    private readonly record struct TraverseSource(string? Url, bool Enabled, string? State);

    private IEnumerable<TraverseSource> TraverseRows()
    {
        foreach (var source in Entries(ReadSetting("traverse.sources")))
        {
            string? url = (string?)source["url"];
            bool enabled = Flag(source, "enabled");
            var status = enabled ? TraverseStatus(TraverseKey(url)) : null;
            yield return new(url, enabled, status == null ? null : Field(status["manifest"], "state"));
        }
    }

    private Node TraverseRow(TraverseSource source, Signal<HashSet<string>> expanded)
    {
        var (url, enabled, state) = source;
        string key = TraverseKey(url);
        string title = url ?? L("remote.traverse.official");
        var controls = Row(SettingToggle(title, () => enabled, on => ChangeTraverse(url, on))).AlignItems(Align.Center).Gap(6);
        if (url != null)
        {
            controls.Add(Design.IconButton("pencil", L("remote.traverse.edit"), () => _ = EditTraverse(url))
                .AccessibleName(L("remote.traverse.edit") + " · " + url));
            controls.Add(Design.IconButton("trash", L("remote.traverse.remove"), () => ChangeTraverse(url, null))
                .AccessibleName(L("remote.traverse.remove") + " · " + url));
        }
        string description = L("remote.traverse.chip." + (state is "live" or "cached" or "bundled" or "failed" ? state : "unchecked"));
        if (state == null) return FluentUI.SettingsCard(title, description, content: controls);
        Node? Details()
        {
            if (TraverseStatus(key) is not { } status) return null;
            var body = Column().AlignItems(Align.Stretch);
            foreach (var line in TraverseDetails(status))
            {
                if (body.Children.Length != 0) body.Add(FluentUI.Separator());
                body.Add(line);
            }
            return body;
        }
        return FluentUI.SettingsExpander(title, () => [Dynamic(Details)], description, headerContent: controls,
            isExpanded: () => expanded.Value.Contains(key), setExpanded: open =>
            {
                var next = new HashSet<string>(expanded.Value);
                if (open) next.Add(key); else next.Remove(key);
                expanded.Value = next;
            });
    }

    private Node[] TraverseDetails(JsonNode source)
    {
        string Word(string key) => L("remote.traverse.status." + key);
        string Timestamp(JsonNode? value, string label) =>
            long.TryParse(value?.ToString(), out var unix) && unix is > 0 and < 253402214400
                ? " · " + label.Replace("%{time}", DateTimeOffset.FromUnixTimeSeconds(unix).ToLocalTime().ToString("g")) : "";
        static Node Line(string title, string value, JsonNode? data)
        {
            var line = Column(SettingsBodyText(title).Wrap(), SettingsDetailText(value)).AlignItems(Align.Stretch).Gap(4);
            if (Field(data, "error") is { Length: > 0 } message)
                line.Add(SettingsDetailText(message).Color(Design.Negative));
            return line.Padding(16, 10);
        }
        var manifest = source["manifest"];
        var state = Field(manifest, "state");
        var summary = state is "live" or "cached" or "bundled" or "failed" ? Word(state) : Word("pending");
        var rows = new List<Node> { Line(Word("manifest"), summary + Timestamp(manifest?["fetched_unix"], Word("fetched")), manifest) };
        foreach (var relay in Entries(source["relays"]))
        {
            var parts = new List<string> { Word("relays_title") };
            if (Field(relay, "region") is { Length: > 0 } region) parts.Add(region);
            if (Flag(relay, "home")) parts.Add(Word("home"));
            parts.Add(relay["latency_ms"] is { } delay ? Word("latency").Replace("%{ms}", delay.ToString()) : Word("unmeasured"));
            rows.Add(Line(Field(relay, "url"), string.Join(" · ", parts), relay));
        }
        foreach (var lookup in Entries(source["lookups"]))
        {
            var check = Field(lookup, "state");
            var status = Word(check is "ok" or "failed" ? check : "pending");
            rows.Add(Line(Field(lookup, "url"), Word("lookups_title") + " · " + status +
                Timestamp(lookup["checked_unix"], L("remote.traverse.checked")), lookup));
        }
        return rows.ToArray();
    }
}
