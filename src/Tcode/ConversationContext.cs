using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private static ulong? ObservedTokenCount(JsonNode? value) =>
        value?.GetValueKind() == System.Text.Json.JsonValueKind.Number ? ParseContextTokens(value) : null;

    internal static (ulong? Used, ulong? Capacity, double? Percent) ContextUsage(JsonNode? status)
    {
        ulong? capacity = ObservedTokenCount(status?["context_window"]);
        if (status?["usage"] is not JsonNode usage) return (null, capacity, null);
        ulong? used = Field(usage, "freshness") is "current" or "last_known" or "compacting" ? ObservedTokenCount(usage["used_tokens"]) : null;
        return (used, capacity, used.HasValue && capacity > 0 ? Math.Min(100d, 100d * used.Value / capacity.Value) : null);
    }

    internal static string ContextPercent(double? percent) => percent switch
    {
        null => "",
        > 0 and < 0.1 => "<0.1%",
        < 10 => percent.Value.ToString("0.#", CultureInfo.InvariantCulture) + "%",
        _ => Math.Round(percent.Value, MidpointRounding.AwayFromZero).ToString(CultureInfo.InvariantCulture) + "%"
    };

    private string ContextTokens(ulong? value)
    {
        if (!value.HasValue) return L("composer.context_unknown");
        double tokens = value.Value;
        return tokens switch
        {
            < 1_000 => tokens.ToString("0", CultureInfo.InvariantCulture),
            < 10_000 => (tokens / 1_000).ToString("0.#", CultureInfo.InvariantCulture) + "k",
            < 1_000_000 => Math.Round(tokens / 1_000, MidpointRounding.AwayFromZero).ToString(CultureInfo.InvariantCulture) + "k",
            _ => (tokens / 1_000_000).ToString("0.#", CultureInfo.InvariantCulture) + "m"
        };
    }

    private JsonNode? WindowDescriptor => Elements(SessionStatus?["provider_option_descriptors"])
        .FirstOrDefault(option => Field(option, "kind") == "select" && Field(option, "role") == "context_window");

    private static Node ContextSheetHandle(AppWindow window, Action close)
    {
        return Row(Stack().Width(36).Height(5).CornerRadius(3).Background(() => window.Theme.Get(Design.Muted).WithAlpha(.3f)))
            .Height(16).AlignItems(Align.Center).Justify(Justify.Center)
            .Draggable(e => { if (e.Phase == DragPhase.Ended && e.Total.Y > 40) close(); }, threshold: 4);
    }

    private void OpenContextUsage(Node anchor)
    {
        string session = SessionId;
        OpenConversationPopover(anchor, () => L("composer.context_window_title"), "context-usage", close =>
            Dynamic(() =>
            {
                _ = Revision;
                return ContextUsageBody(() =>
                {
                    close();
                    if (session == SessionId && !ViewOnly && !Flag(SessionStatus, "conversation_read_only") && WindowDescriptor is { } descriptor)
                        _ = EditContextWindow(session, descriptor);
                });
            }));
    }

    private void OpenConversationPopover(Node anchor, Func<string> title, string testId, Func<Action, Node> build, float width = 266)
    {
        if (WindowHost is not { } host || conversationScope is not { IsDisposed: false } scope) return;
        string session = SessionId;
        bool compact = Design.Compact;
        var life = new Fuju.Scope(scope, this);
        life.Run(() =>
        {
            Node? layer = null;
            CancellationTokenRegistration cancelled = default;
            void Close()
            {
                if (layer == null) return;
                host.RemoveOverlay(layer);
                layer = null;
                cancelled.Dispose();
                life.Dispose();
                if (anchor.IsMounted) anchor.Focus();
            }
            string Title()
            {
                _ = LanguageRevision;
                return title();
            }
            var body = Dynamic(() =>
            {
                _ = LanguageRevision;
                return build(Close);
            });
            var dismiss = Stack().AlignSelf(Align.Stretch, Align.Stretch)
                .Background(Design.Compact ? window.Theme.Get(Design.Scrim) : Color.Transparent)
                .OnPointerPressed(e => e.Handled = true)
                .OnPointerReleased(e => { e.Handled = true; window.Post(Close); });
            Node surface;
            if (Design.Compact)
            {
                var header = Dynamic(() => Row(Text(Title()).FontSize(16).LineHeight(24).FontWeight(500).Grow(),
                        SubtleButton(L("mobile.cancel"), Close).Height(44))
                    .Padding(16, 0).Height(48).AlignItems(Align.Center));
                surface = Column(ContextSheetHandle(window, Close), header, SettingsDivider(),
                    ScrollView(Column(body).AlignItems(Align.Stretch).Padding(16)).MaxHeight(Math.Max(32, window.Size.Height - 96)))
                    .AlignItems(Align.Stretch).CornerRadius(new CornerRadii(14, 14, 0, 0))
                    .Border(1, Design.Border).Background(Design.Popover).Elevation(Design.OverlayShadow).Clip();
                layer = Stack(dismiss, surface.AlignSelf(Align.Stretch, Align.End)).AlignItems(Align.Stretch);
            }
            else
            {
                surface = Column(ScrollView(body.Padding(16)).MaxHeight(Math.Max(32, window.Size.Height - 16)))
                    .AlignItems(Align.Stretch).Background(Design.Popover).Border(1, Design.Border)
                    .CornerRadius(12).Elevation(Design.OverlayShadow).Clip();
                layer = new ComposerPopoverPlacement(dismiss, surface, anchor.BoundsInWindow, width);
            }
            surface.Role(SemanticRole.Dialog).AccessibleName(Title).TestId(testId);
            layer.Focusable().FocusScope(contain: true).Font(Design.Sans).OnKeyDown(e =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Close(); }
            });
            host.ShowOverlay(layer, modal: true);
            cancelled = Unmounted.Register(() => host.AppWindow.Post(Close));
            layer.Focus();
            Effect.Start(() =>
            {
                if (SessionId != session || Design.Compact != compact) window.Post(Close);
            });
        });
    }

    private Node ContextUsageBody(Action edit)
    {
        var usage = SessionStatus?["usage"];
        var (used, capacity, percent) = ContextUsage(SessionStatus);
        bool compact = Design.Compact;
        Node Secondary(string label) => Text(label).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16).Color(Design.Muted).Wrap();
        Node Caption(string label) => Text(label).FontSize(12).LineHeight(16).FontWeight(500).Color(Design.Muted);
        string amount = ContextTokens(used) + (capacity.HasValue ? "/" + ContextTokens(capacity) : "");
        string pct = percent.HasValue ? ContextPercent(percent) + " · " : "";
        var title = Row(Caption(L("composer.context_window_title"))).Grow().Gap(4).AlignItems(Align.Center);
        if (!ViewOnly && !Flag(SessionStatus, "conversation_read_only") && WindowDescriptor != null)
            title.Add(Design.IconButton("pencil", L("composer.context_window_edit"), edit, 12, compact ? 44 : 20).Focusable().TestId("context-edit"));
        var body = Column(Row(title, Secondary(pct + amount).Font(Design.Mono)).AlignItems(Align.Center).Gap(12))
            .Gap(8).AlignItems(Align.Stretch);
        if (percent.HasValue) body.Add(ContextUsageBar(percent.Value, 6, percent > 90 ? Design.Danger : Design.Blue));
        string freshness = Field(usage, "freshness") switch
        {
            "current" when used.HasValue => "composer.context_latest",
            "last_known" => "composer.context_last_known", "compacting" => "chat.context_compacting",
            _ => "composer.context_updating"
        };
        body.Add(Secondary(L(freshness)));
        if (ObservedTokenCount(usage?["total_processed_tokens"]) is ulong processed)
            body.Add(Row(Secondary(L("composer.total_processed")).Grow(), Secondary(ContextTokens(processed))).Gap(12));
        string provider = Field(SessionStatus, "provider");
        if (provider.Length > 0)
            body.Add(Secondary(L("composer.compacts_automatically").Replace("%{provider}", ProviderTitle(provider))).Padding(0, 4, 0, 0));

        string id = Field(SessionStatus, "requested_profile_id");
        if (id.Length == 0) id = BuiltinProfile(provider);
        var account = Providers?["provider_usage"]?[id];
        var harness = Elements(Providers?["harnesses"]).FirstOrDefault(row => Field(row, "provider") == provider);
        var builtin = Settings?["providers"]?[ProviderKey(provider)];
        if (account == null || (account["error"] == null && !Elements(account["windows"]).Any()) ||
            !SupportsUsage(provider, harness?["endpoint"], builtin, id == BuiltinProfile(provider) ? builtin : Settings?["profiles"]?[id])) return body;
        string plan = Field(account, "plan").Trim();
        string trailing = plan.Length > 0 ? char.ToUpperInvariant(plan[0]) + plan[1..]
            : L("usage.updated").Replace("%{when}", TimeLabel((long?)account["fetched_at"] ?? 0));
        body.Add(SettingsDivider());
        body.Add(Row(Caption(L("usage.title")).Grow(), Caption(trailing)).Gap(12).AlignItems(Align.Center));
        if (account["error"] != null) body.Add(Secondary(L("usage.unavailable")));
        foreach (var limit in Elements(account["windows"]))
            body.Add(UsageWindowRow(limit, context: true));
        return body;
    }

    private Node ContextUsageBar(double percent, float height, Fuju.Theming.ColorToken fill)
    {
        float fraction = Math.Clamp((float)percent / 100, 0, 1);
        var bar = Row().Height(height).AlignItems(Align.Stretch).Clip().CornerRadius(height / 2)
            .Background(() => window.Theme.Get(Design.Muted).WithAlpha(.15f))
            .Role(SemanticRole.ProgressIndicator).Semantics(s => s.Range(percent, 0, 100));
        if (fraction > 0) bar.Add(Spacer().Grow(fraction).Background(fill));
        if (fraction < 1) bar.Add(Spacer().Grow(1 - fraction));
        return bar;
    }
}
