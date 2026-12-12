using System.Runtime.CompilerServices;
using Fuju;
using Fuju.Fluent;

namespace Tcode;

// Keep Fuju's popup, input and accessibility behavior; only the destructive item's label changes.
internal sealed class TcodeFluentDesign : FluentDesign
{
    private static readonly ConditionalWeakTable<MenuEntry, object> DestructiveItems = new();
    public override MenuPresenter Menus { get; } = new TcodeMenus();

    internal static MenuEntry DestructiveItem(string label, Action action)
    {
        var entry = UI.MenuFlyoutItem(label, action);
        DestructiveItems.GetOrCreateValue(entry);
        return entry;
    }

    private sealed class TcodeMenus : FluentMenuPresenter
    {
        public override MenuFlyoutItemNodes Item(MenuEntry entry, bool checkColumn, bool iconColumn)
        {
            var nodes = base.Item(entry, checkColumn, iconColumn);
            if (DestructiveItems.TryGetValue(entry, out _))
            {
                foreach (var child in nodes.Row.Children)
                    if (child is TextNode text) text.Color(Design.Negative);
            }
            return nodes;
        }
    }
}
