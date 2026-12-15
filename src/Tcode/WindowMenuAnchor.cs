using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

internal sealed class WindowMenuAnchor : Layout
{
    private readonly Node anchor;
    private MenuEntry[] entries = [];
    private Point point;

    internal WindowMenuAnchor(Node content)
    {
        anchor = Spacer().MenuFlyout(() => entries).Role(SemanticRole.GenericContainer).Focusable(false);
        AddChild(content);
        AddChild(anchor);
    }

    internal static Node Attach(Node button, MenuEntry[] options) => Attach(button, () => options);

    internal static Node Attach(Node button, Func<MenuEntry[]> options)
    {
        if (!OperatingSystem.IsBrowser()) return button.MenuFlyout(options);
        return button.Semantics(s => s.HasPopup(PopupKind.Menu)).Clickable(() =>
        {
            for (Node? node = button; node != null; node = node.Parent)
                if (node is WindowMenuAnchor owner)
                {
                    owner.Open(button, options());
                    break;
                }
        });
    }

    internal static Action Action(AppWindow window, Action action) =>
        OperatingSystem.IsBrowser() ? () =>
        {
            PopupNode.Current?.Close();
            window.Post(action);
        } : action;

    private void Open(Node button, MenuEntry[] options)
    {
        entries = options;
        var bounds = button.BoundsInWindow;
        point = new Point(bounds.X, bounds.Bottom);
        anchor.SetPosition(point);
        MenuBehaviour.Of(anchor)!.Open();
    }

    protected override Size Arrange(LayoutChildren children, Constraints constraints)
    {
        var size = children[0].Measure(constraints);
        children[0].Place(0, 0);
        children[1].Measure(Constraints.Tight(new Size(1, 1)));
        children[1].Place(point.X, point.Y);
        return size;
    }
}
