using Fuju;
using Fuju.Accessibility;
using Fuju.Graphics;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class ThreadMenuSemantics(Func<bool> open) : ISemanticBehaviour
    {
        public void Describe(SemanticsBuilder semantics) => semantics.Actions(SemanticActions.ShowContextMenu);
        public bool Perform(Node node, in SemanticActionRequest request) => request.Action == SemanticAction.ShowContextMenu && open();
    }

    private sealed class ThreadMenuFrame : Layout
    {
        internal ThreadMenuFrame(Node content) => AddChild(content);

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var size = children[0].Measure(constraints);
            children[0].Place(0, 0);
            return size;
        }

        protected override void PaintContent(PaintContext context)
        {
            if (WindowHost is not { } host) return;
            var bounds = new Rect(0, 0, Bounds.Width, Bounds.Height);
            var ink = host.Theme.IsDark ? Color.Black : host.Theme.Get(Design.Ink);
            var corners = new CornerRadii(12);
            context.DrawShadow(bounds, corners, new BoxShadow(0, 1, 4, 0, ink.WithAlpha(.06f)));
            context.DrawShadow(bounds, corners, new BoxShadow(0, 16, 80, -12, ink.WithAlpha(.22f)));
        }
    }

    private sealed class ThreadMenuPlacement : Layout
    {
        private readonly Point point;
        private readonly float contentHeight;

        internal ThreadMenuPlacement(Node dismiss, Node list, Point point, float contentHeight)
        {
            this.point = point;
            this.contentHeight = contentHeight;
            AddChild(dismiss);
            AddChild(list);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            children[0].Measure(Constraints.Tight(new Size(width, height)));
            children[0].Place(0, 0);
            float h = Math.Min(contentHeight, Math.Max(1, height - 16));
            float max = Math.Min(420, Math.Max(1, width - 16));
            // Measure max-content before imposing the viewport. An offered finite width
            // makes a stretched scroll surface expand even when each label is short.
            float intrinsic = children[1].Measure(new Constraints(0, float.PositiveInfinity, h, h)).Width;
            float w = Math.Clamp(intrinsic, Math.Min(160, max), max);
            children[1].Measure(Constraints.Tight(new Size(w, h)));
            children[1].Place(Math.Clamp(point.X, 8, Math.Max(8, width - w - 8)),
                Math.Clamp(point.Y, 8, Math.Max(8, height - h - 8)));
            return new Size(width, height);
        }
    }

    private bool OpenThreadMenu(Node anchor, Point point, string title, Func<List<ThreadAction>> choices, bool pointer)
    {
        if (WindowHost is not { } host || sidebarScope is not { IsDisposed: false } owner) return false;
        var actions = choices();
        if (actions.Count == 0) return false;
        var lifetime = new Fuju.Scope(owner, this);
        lifetime.Run(() =>
        {
            if (pointer) anchor.Background(Design.Hover);
            Node? layer = null;
            CancellationTokenRegistration cancel = default;
            void Close()
            {
                if (layer == null) return;
                host.RemoveOverlay(layer);
                layer = null;
                cancel.Dispose();
                lifetime.Dispose();
                if (anchor.IsMounted)
                {
                    if (pointer) anchor.Background(Color.Transparent);
                    anchor.Focus();
                }
            }
            void Choose(ThreadAction action)
            {
                Close();
                void Invoke()
                {
                    if (!owner.IsDisposed) choices().FirstOrDefault(item => item.Key == action.Key && item.Enabled)?.Execute?.Invoke();
                }
                if (sidebarDispatcher is { } dispatcher) dispatcher.Post(_ => Invoke(), null);
                else host.AppWindow.Post(() => owner.Run(Invoke));
            }
            var rows = new List<Node>();
            var items = Column().AlignItems(Align.Stretch);
            // A GPUI menu keeps touch targets and separator margins when it overflows. Captions and
            // separator strokes flex down to their content minimum before the list begins scrolling.
            int separators = actions.Count(a => a.Execute == null && a.Label.Length == 0);
            int captions = actions.Count(a => a.Execute == null && a.Label.Length > 0);
            int buttons = actions.Count - separators - captions;
            float minimum = 10 + buttons * 44 + separators * 8 + captions * 16;
            float available = Math.Max(0, window.Size.Height - 16 - minimum);
            float stroke = Math.Clamp(available / Math.Max(1, separators), 0, 1);
            float captionHeight = 16 + Math.Clamp((available - separators * stroke) / Math.Max(1, captions), 0, 12);
            float contentHeight = 10;
            foreach (var action in actions)
            {
                if (action.Execute == null && action.Label.Length == 0)
                {
                    items.Add(Column(Spacer().Height(stroke).Background(Design.Border)).Height(8 + stroke)
                        .AlignItems(Align.Stretch).Justify(Justify.Center).Padding(4, 0));
                    contentHeight += 8 + stroke;
                    continue;
                }
                if (action.Execute == null)
                {
                    items.Add(Row(Text(action.Label).FontSize(12).LineHeight(16).Foreground(Design.Muted))
                        .Padding(12, 0).AlignItems(Align.Center).Height(captionHeight));
                    contentHeight += captionHeight;
                    continue;
                }
                Node icon = action.Checked == true ? Design.Icon("check", 16) : Spacer().Width(16);
                var row = Row(icon, Text(action.Label).FontSize(16).LineHeight(24).MaxLines(1))
                    .Height(44).Padding(8, 0).Gap(8).AlignItems(Align.Center).CornerRadius(8)
                    .Foreground(action.Danger ? Design.Negative : action.Enabled ? Design.Ink : Design.Muted)
                    .Role(action.Checked.HasValue ? SemanticRole.MenuItemCheckBox : SemanticRole.MenuItem)
                    .AccessibleName(action.Label);
                if (action.Checked.HasValue) row.Semantics(s => s.Toggled(action.Checked));
                if (action.Enabled)
                {
                    row.Hover(s => s.Background(Design.Hover)).FocusVisible(s => s.Background(Design.Active))
                        .Clickable(() => Choose(action));
                    rows.Add(row);
                }
                else row.Semantics(s => s.Disabled());
                contentHeight += 44;
                items.Add(row);
            }
            var menu = Column(ScrollView(items).Grow()).Padding(5, 4)
                .AlignItems(Align.Stretch).Background(Design.Popover).Border(1, Design.Border).CornerRadius(12)
                .Clip().Role(SemanticRole.Menu).AccessibleName(title).TestId("thread-actions");
            var dismiss = Stack().Background(Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
            var placement = new ThreadMenuPlacement(dismiss, new ThreadMenuFrame(menu), point, contentHeight);
            layer = placement.Font(Design.Sans).FocusScope(contain: true).OnKeyDown(e =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Close(); return; }
                int index = rows.FindIndex(row => row == host.FocusedNode);
                int next = e.Key == Key.ArrowDown ? (index + 1) % rows.Count :
                    e.Key == Key.ArrowUp ? (index + rows.Count - 1) % rows.Count :
                    e.Key == NamedKey.Home ? 0 : e.Key == NamedKey.End ? rows.Count - 1 : -1;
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
