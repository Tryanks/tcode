using Fuju;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class ThreadMenuSemantics(Func<bool> open) : ISemanticBehaviour
    {
        public void Describe(SemanticsBuilder semantics) => semantics.Actions(SemanticActions.ShowContextMenu);
        public bool Perform(Node node, in SemanticActionRequest request) => request.Action == SemanticAction.ShowContextMenu && open();
    }

    private sealed class ThreadMenuPlacement : Layout
    {
        private readonly Point point;
        private readonly int count;

        internal ThreadMenuPlacement(Node dismiss, Node list, Point point, int count)
        {
            this.point = point;
            this.count = count;
            AddChild(dismiss);
            AddChild(list);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            children[0].Measure(Constraints.Tight(new Size(width, height)));
            children[0].Place(0, 0);
            float w = Math.Min(240, Math.Max(1, width - 16));
            float h = Math.Min(count * 36 + 10, Math.Max(1, height - 16));
            children[1].Measure(Constraints.Tight(new Size(w, h)));
            children[1].Place(Math.Clamp(point.X, 8, Math.Max(8, width - w - 8)),
                Math.Clamp(point.Y, 8, Math.Max(8, height - h - 8)));
            return new Size(width, height);
        }
    }

    private bool OpenThreadMenu(Node anchor, Point point, string title, Func<List<ThreadAction>> choices)
    {
        if (WindowHost is not { } host || sidebarScope is not { IsDisposed: false } owner) return false;
        var actions = choices();
        if (actions.Count == 0) return false;
        var lifetime = new Fuju.Scope(owner, this);
        lifetime.Run(() =>
        {
            Node? layer = null;
            CancellationTokenRegistration cancel = default;
            void Close()
            {
                if (layer == null) return;
                host.RemoveOverlay(layer);
                layer = null;
                cancel.Dispose();
                lifetime.Dispose();
                if (anchor.IsMounted) anchor.Focus();
            }
            void Choose(ThreadAction action)
            {
                Close();
                void Invoke()
                {
                    if (!owner.IsDisposed) choices().FirstOrDefault(item => item.Label == action.Label)?.Execute();
                }
                if (sidebarDispatcher is { } dispatcher) dispatcher.Post(_ => Invoke(), null);
                else host.AppWindow.Post(() => owner.Run(Invoke));
            }
            var rows = actions.Select(action => Row(Text(action.Label).FontSize(14).MaxLines(1).Grow())
                .Height(36).Padding(10, 0).AlignItems(Align.Center).CornerRadius(5)
                .Hover(s => s.Background(Design.Hover)).FocusVisible(s => s.Background(Design.Active))
                .Role(SemanticRole.MenuItem).AccessibleName(action.Label).Clickable(() => Choose(action))).ToArray();
            var menu = Column(ScrollView(Column(rows).AlignItems(Align.Stretch)).Grow()).Padding(4)
                .AlignItems(Align.Stretch).Background(Design.Popover).Border(1, Design.Border).CornerRadius(8)
                .Elevation(ThemeElevation.Popup).Clip().Role(SemanticRole.Menu).AccessibleName(title).TestId("thread-actions");
            var dismiss = Stack().Background(Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
            var placement = new ThreadMenuPlacement(dismiss, menu, point, rows.Length);
            layer = placement.Font(Design.Sans).FocusScope(contain: true).OnKeyDown(e =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Close(); return; }
                int index = Array.FindIndex(rows, row => row == host.FocusedNode);
                int next = e.Key == Key.ArrowDown ? (index + 1) % rows.Length :
                    e.Key == Key.ArrowUp ? (index + rows.Length - 1) % rows.Length :
                    e.Key == NamedKey.Home ? 0 : e.Key == NamedKey.End ? rows.Length - 1 : -1;
                if (next < 0) return;
                e.Handled = true;
                rows[next].Focus();
                Scroller.BringIntoView(rows[next]);
            });
            host.ShowOverlay(layer, modal: true);
            string sourcePage = Page;
            int access = threadAccessRevision;
            Effect.Start(() =>
            {
                _ = Revision;
                if (Page != sourcePage || access != threadAccessRevision) Close();
            });
            cancel = Unmounted.Register(() => host.AppWindow.Post(Close));
            rows[0].Focus();
        });
        return true;
    }
}
