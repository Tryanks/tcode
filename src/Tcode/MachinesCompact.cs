using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using Fuju.Graphics;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Machines
{
    private static Node CompactMachineEntry(string name, Action choose, Node? trailing = null, IEnumerable<string>? descriptions = null)
    {
        var labels = Column(Text(name).FontSize(16).LineHeight(24).FontWeight(500).Color(Design.Ink).MaxLines(1))
            .AlignItems(Align.Stretch).Gap(2).Grow().MinWidth(0);
        if (descriptions != null)
            foreach (string description in descriptions)
                labels.Add(Text(description).FontSize(14).LineHeight(20).Color(Design.Muted).MaxLines(1));
        var row = Row(labels).AlignItems(Align.Center).Gap(12).MinHeight(56).Padding(12, 8)
            .Role(SemanticRole.Button).AccessibleName(name).Focusable().Hover(s => s.Background(Design.Hover)).Clickable(choose);
        if (trailing != null) row.Add(trailing);
        return row;
    }

    private Node CompactMachineGroup(string id, string name, IReadOnlyCollection<string> devices)
    {
        string count = locale.Get(devices.Contains("") ? "hosts.group_machines_with_local" :
            devices.Count == 1 ? "hosts.group_machine_one" : "hosts.group_machines").Replace("%{count}", devices.Count.ToString());
        return CompactMachineEntry(name, () => ShowGroup(id), Group == id ? Design.Icon("check", 16).Foreground(Design.Muted) : null, [count]);
    }

    private sealed record MachineAction(string Label, Action Run, Func<bool>? Enabled = null);

    private Node CompactMachineRow(string id, MachineAction[] entries)
    {
        var host = LookupHost(id);
        string name = (string?)host?["label"] ?? (string?)host?["name"] ?? HostName(id);
        var descriptions = new List<string>();
        if (host?["label"] != null && (string?)host["name"] is { Length: > 0 } machine)
            descriptions.Add(locale.Get("machines.label.machine_name").Replace("%{name}", machine));
        if ((string?)host?["space_name"] is { Length: > 0 } space)
            descriptions.Add(locale.Get("member.space").Replace("%{space}", space));
        if (hiddenMembers.Contains(id)) descriptions.Add(locale.Get("hosts.hidden_in_group"));
        if (id.Length > 0 && workspaces.TryGetValue(id, out var active)) descriptions.Add(active.MachineStatus);
        var tail = Row().AlignItems(Align.Center).Gap(8);
        if (open.Contains(id)) tail.Add(Design.Icon("check", 16).Foreground(Design.Muted));
        if (entries.Length > 0)
        {
            var label = locale.Get("hosts.actions").Replace("%{name}", name);
            Node? anchor = null;
            anchor = Design.IconButton("ellipsis", label, () => OpenMachineActions(anchor!, label, entries), 16, 44)
                .Semantics(s => s.HasPopup(PopupKind.Menu));
            tail.Add(anchor);
        }
        return CompactMachineEntry(name, () => ShowHost(id), tail, descriptions);
    }

    private void OpenMachineActions(Node anchor, string label, IReadOnlyList<MachineAction> entries)
    {
        if (WindowHost is not { } host || machineScope is not { IsDisposed: false } owner) return;
        var scope = new Fuju.Scope(owner, this);
        scope.Run(() =>
        {
            Node? layer = null;
            CancellationTokenRegistration cancellation = default;
            void Close()
            {
                if (layer == null) return;
                host.RemoveOverlay(layer);
                layer = null;
                cancellation.Dispose();
                scope.Dispose();
                if (anchor.IsMounted) anchor.Focus();
            }
            var list = Column().AlignItems(Align.Stretch);
            foreach (var entry in entries)
            {
                void Choose()
                {
                    Close();
                    window.Post(() =>
                    {
                        if (!owner.IsDisposed && entry.Enabled?.Invoke() != false) owner.Run(entry.Run);
                    });
                }
                list.Add(Row(Spacer().Width(16), Text(entry.Label).FontSize(14).LineHeight(20).MaxLines(1))
                    .Height(28).Padding(8, 0).Gap(8).AlignItems(Align.Center).CornerRadius(8)
                    .Foreground(Design.Ink).Hover(s => s.Background(Design.Hover)).FocusVisible(s => s.Background(Design.Active))
                    .Role(SemanticRole.MenuItem).AccessibleName(entry.Label).Focusable().Clickable(Choose)
                    .Enabled(entry.Enabled ?? (() => true)));
            }
            var menu = Column(ScrollView(list).Grow()).AlignItems(Align.Stretch).Padding(5)
                .CornerRadius(12).Background(Design.Popover).Border(1, Design.Border).Clip()
                .Role(SemanticRole.Menu).AccessibleName(label).TestId("saved-machine-actions");
            var dismiss = Stack().Background(Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
            var bounds = anchor.BoundsInWindow;
            // The 44px touch target surrounds a 24px menu button. The popover opens
            // four pixels from the button, leaving the larger target available to touch.
            float centerY = bounds.Y + bounds.Height / 2;
            var point = new Point(bounds.X, centerY + 16);
            layer = new CompactMenuPlacement(dismiss, new CompactMenuFrame(menu), point, 10 + 28 * entries.Count,
                    centerY - 16)
                .Focusable().FocusScope(contain: true).Font(Design.Sans).OnKeyDown(e =>
                {
                    if (e.Key == Key.Escape) { e.Handled = true; Close(); }
                    else if (e.Key == Key.ArrowDown || e.Key == Key.ArrowUp)
                    {
                        e.Handled = true;
                        host.MoveFocus(e.Key == Key.ArrowUp);
                    }
                });
            host.ShowOverlay(layer, modal: true);
            cancellation = Unmounted.Register(() => window.Post(Close));
            layer.Focus();
        });
    }

    private Node CompactPairingPage()
    {
        string? attempted = null;
        bool ValidAddress()
        {
            string address = Address.Trim();
            if (address.Length == 0) return true;
            if (!System.Net.IPAddress.TryParse(address, out var ip)) return false;
            return ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork ? ip.ToString() == address :
                !address.Contains('%') && !address.Contains('[') && !address.Contains(']');
        }
        bool Ready() => !PairBusy && PairLinks.CanPair(Invitation) && ValidAddress();
        void Changed(string value)
        {
            if (value != Invitation) { PairNeedsAddress = false; Address = ""; }
            Invitation = value;
            Failure = "";
            if (!Ready() || attempted == value.Trim()) return;
            attempted = value.Trim();
            _ = Pair();
        }
        var invitation = CompactPairField(() => Invitation, Changed,
            "hosts.pair.invitation", "hosts.pair.invitation_placeholder");
        invitation.OnKeyDown(e => { if (e.Key == Key.Enter && Ready()) { e.Handled = true; _ = Pair(); } });
        var field = Column(Text(locale.Get("hosts.pair.invitation")).FontSize(12).LineHeight(16).Color(Design.Muted), new PairFieldFrame(invitation))
            .AlignItems(Align.Stretch).Gap(6);
        var form = Column(Design.WrappedLabel(locale.Get("hosts.pair.description")).FontSize(14).LineHeight(20).Color(Design.Muted), field)
            .AlignItems(Align.Stretch).Gap(24);
        var badInvite = locale.Get("hosts.pair.bad_invite");
        form.Add(Show(() => Failure.Length > 0 || Invitation.Trim().Length > 0 && !PairLinks.CanPair(Invitation),
            () => Text(() => Failure.Length > 0 ? Failure : badInvite).FontSize(14).LineHeight(20).Color(Design.Negative).Wrap()));
        form.Add(Show(() => PairBusy, () => Text(locale.Get("hosts.pair.connecting")).FontSize(14).LineHeight(20).Color(Design.Muted)));
        form.Add(Show(() => PairNeedsAddress, () => Column(
            Text(locale.Get("hosts.pair.address")).FontSize(16).LineHeight(24),
            Design.WrappedLabel(locale.Get("hosts.pair.address_description")).FontSize(14).LineHeight(20).Color(Design.Muted),
            new PairFieldFrame(CompactPairField(() => Address, v => { Address = v; Failure = ""; }, "hosts.pair.address", "hosts.pair.address_placeholder")),
            Show(() => !ValidAddress(), () => Text(locale.Get("hosts.pair.bad_address")).FontSize(14).LineHeight(20).Color(Design.Negative)))
            .AlignItems(Align.Stretch).Gap(6)));
#if IOS || ANDROID
        form.Add(Button(locale.Get("hosts.pair.scan"), ScanInvitation).Enabled(() => !PairBusy));
#endif
        string label = locale.Get("hosts.pair.action");
        var connect = Row(Text(label).FontSize(16).LineHeight(24).Color(Color.White)).Height(32)
            .AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(8).Background(Design.Blue)
            .Role(SemanticRole.Button).AccessibleName(label).Focusable().Clickable(Pair).Enabled(Ready).Opacity(() => Ready() ? 1 : .5f);
        window.Post(() => { if (invitation.IsMounted) invitation.Focus(); });
        return Column(ScrollView(Column(form).AlignItems(Align.Stretch).Padding(16, 24)).Grow(),
            Column(connect).AlignItems(Align.Stretch).Padding(16, 8, 16, 16)).AlignItems(Align.Stretch).Grow();
    }

    private sealed class PairFieldFrame : Layout
    {
        private bool focused;

        internal PairFieldFrame(TextEditorNode field)
        {
            field.OnFocusChanged(value => { focused = value; InvalidatePaint(); });
            AddChild(field);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var size = children[0].Measure(constraints);
            children[0].Place(0, 0);
            return size;
        }

        protected override void PaintContent(PaintContext context)
        {
            if (!focused || WindowHost is not { } host) return;
            var color = host.Theme.IsDark ? Color.Black.WithAlpha(.375f) : host.Theme.Get(Design.Ink).WithAlpha(.18f);
            context.DrawShadow(new Rect(0, 0, Bounds.Width, Bounds.Height), new CornerRadii(8), new BoxShadow(0, 6, 32, -8, color));
        }
    }

    private TextEditorNode CompactPairField(Func<string> read, Action<string> write, string label, string placeholder) =>
        TextField(read, write).Placeholder(locale.Get(placeholder)).AccessibleName(locale.Get(label)).ClearButton(false)
            .FontSize(16).LineHeight(24).Height(44).Padding(10, 0).CornerRadius(8).Border(1, Design.Input)
            .Background(window.Theme.Get(Design.Canvas).WithAlpha(1))
            .Focused(s => s.Border(1, window.Theme.Get(Design.Ink).WithAlpha(.22f)).Background(window.Theme.Get(Design.Canvas).WithAlpha(1)));
}

public sealed partial class Workspace
{
    internal async Task EditMachineLabel(string id, string name, string? label, Func<Task> reload)
    {
        string title = L("machines.label.title").Replace("%{name}", label ?? name);
        string value = label ?? "";
        bool save = await SettingsDialog(title, done =>
        {
            var field = TextField(() => value, text => value = text).Placeholder(name).AccessibleName(title);
            var body = Column(field, Text(L("machines.label.note")).FontSize(Design.Compact ? 14 : 12).Color(Design.Muted).Wrap(),
                Row(AlertButton(L("settings.cancel"), () => done(false)),
                    AlertButton(L("machines.label.save"), () => done(true), primary: true)).Gap(8).Justify(Justify.End))
                .AlignItems(Align.Stretch).Gap(12);
            window.Post(() => { if (field.IsMounted) field.Focus(); });
            return body;
        });
        if (!save) return;
        await ChangeHosting("set_label", new System.Text.Json.Nodes.JsonObject { ["machine"] = id, ["label"] = OptionalValue(value) }, "group");
        await reload();
    }
}
