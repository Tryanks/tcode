using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Signal<(string Session, bool Branches)?> activeCheckoutMenu = new(null);

    private void OpenCheckoutMenu(Node anchor, bool branches, bool panelsHead)
    {
        if (WindowHost is not { } host || conversationScope is not { IsDisposed: false } scope || !ComposerEditable ||
            Flag(SessionStatus, "checkout_blocked")) return;
        if (activeCheckoutMenu.Value.HasValue) return;
        string session = SessionId;
        activeCheckoutMenu.Value = (session, branches);
        var lifetime = new Fuju.Scope(scope, this);
        lifetime.Run(() =>
        {
            Node? layer = null;
            CancellationTokenRegistration cancelled = default;
            void Close()
            {
                if (layer == null) return;
                activeCheckoutMenu.Value = null;
                host.RemoveOverlay(layer);
                layer = null;
                cancelled.Dispose();
                lifetime.Dispose();
                if (anchor.IsMounted) anchor.Focus();
            }
            var list = Dynamic(() =>
            {
                _ = Revision;
                bool newWorktree = Field(SessionStatus?["draft_workspace"], "kind") == "new_worktree";
                bool worktree = newWorktree || SessionStatus?["worktree"] != null;
                string current = newWorktree ? Field(SessionStatus?["draft_workspace"], "base") : Field(SessionStatus, "git_branch");
                var rows = Column().Gap(2).AlignItems(Align.Stretch);
                void SetMode(bool create, string branch) => Command("set_draft_workspace", new() { ["session_id"] = session,
                    ["mode"] = create ? new JsonObject { ["kind"] = "new_worktree", ["base"] = branch } : new JsonObject { ["kind"] = "local_checkout" } });
                void Option(string name, bool selected, Action choose)
                {
                    var row = Row(Text(name).FontSize(Design.Compact ? 16 : 14).LineHeight(20).MaxLines(1).Grow())
                        .Padding(8, 4).MinHeight(Design.Compact ? 44 : 28).Gap(8).AlignItems(Align.Center).CornerRadius(8)
                        .Hover(style => style.Background(Design.Hover)).Focusable().Role(SemanticRole.MenuItem)
                        .AccessibleName(name).Semantics(s => s.Selected(selected)).Clickable(() =>
                        {
                            Close();
                            if (session == SessionId && ComposerEditable && !Flag(SessionStatus, "checkout_blocked")) choose();
                        });
                    if (selected) row.Add(Design.Icon("check", 16).Foreground(Design.Blue));
                    rows.Add(row);
                }
                if (branches)
                {
                    if (newWorktree) rows.Add(Text(L("composer.worktree_base")).FontSize(12).Color(Design.Muted).Padding(8, 4));
                    var names = Elements(SessionStatus?["branches"]).Select(item => item.ToString()).ToArray();
                    if (names.Length == 0) rows.Add(Text(L("composer.loading")).FontSize(12).Color(Design.Muted).Padding(8, 4));
                    foreach (string name in names)
                        Option(name, name == current, () =>
                        {
                            if (newWorktree) SetMode(true, name);
                            else Command("checkout_branch", new() { ["session_id"] = session, ["branch"] = name });
                        });
                }
                else
                {
                    rows.Add(Text(L("composer.workspace")).FontSize(12).LineHeight(16).Color(Design.Muted).Padding(8, 4));
                    Option(L("composer.local_checkout"), !worktree, () => SetMode(false, current));
                    Option(L("composer.new_worktree"), worktree, () => SetMode(true, Field(SessionStatus, "git_branch")));
                }
                return rows;
            });
            var menu = Column(ScrollView(list).MaxHeight(Math.Min(280, Math.Max(1, window.Size.Height - 32))))
                .AlignItems(Align.Stretch).Padding(8, 10, 8, 8).CornerRadius(12).Border(1, Design.Border).Background(Design.Popover)
                .Clip().Role(SemanticRole.Menu).TestId(branches ? "checkout-branches-menu" : "checkout-location-menu");
            var outside = Stack().AlignSelf(Align.Stretch, Align.Stretch).Background(Color.Transparent)
                .OnPointerPressed(e => e.Handled = true).OnPointerReleased(e => { e.Handled = true; window.Post(Close); });
            layer = new ComposerPopoverPlacement(outside, new CompactMenuFrame(menu), anchor.BoundsInWindow, branches ? 230 : 210,
                below: panelsHead, rightAligned: branches, offset: 0);
            layer.Font(Design.Sans).Focusable().FocusScope(contain: true).OnKeyDown(e =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Close(); }
            });
            host.ShowOverlay(layer, modal: true);
            cancelled = scope.CancellationToken.Register(() => host.AppWindow.Post(Close));
            layer.Focus();
            if (branches) Command("load_branches", new() { ["session_id"] = session });
        });
    }
}
