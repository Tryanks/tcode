using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Machines
{
    private abstract record Tiles;
    private sealed record Tile(Workspace Host) : Tiles;
    private sealed record Division(Tiles First, Tiles Second, bool Vertical) : Tiles;

    [State] private partial Tiles? Arrangement { get; set; }
    [State] private partial bool EnlargeMachine { get; set; }

    private static IEnumerable<Workspace> Views(Tiles tree) => tree is Tile leaf ? [leaf.Host] :
        Views(((Division)tree).First).Concat(Views(((Division)tree).Second));

    private static Tiles? Replace(Tiles tree, Workspace host, Tiles? replacement)
    {
        if (tree is Tile leaf) return leaf.Host == host ? replacement : tree;
        var split = (Division)tree;
        var a = Replace(split.First, host, replacement);
        var b = Replace(split.Second, host, replacement);
        if (a == null) return b;
        if (b == null) return a;
        return split with { First = a, Second = b };
    }

    private static Rect Region(Tiles tree, Workspace host, Rect area)
    {
        while (tree is Division split)
        {
            bool first = Views(split.First).Contains(host);
            float x = area.X, y = area.Y, w = area.Width, h = area.Height;
            if (split.Vertical)
            {
                h /= 2;
                if (!first) y += h;
            }
            else
            {
                w /= 2;
                if (!first) x += w;
            }
            area = new Rect(x, y, w, h);
            tree = first ? split.First : split.Second;
        }
        return area;
    }

    private bool GroupRail => !Choosing && Group.Length > 0 &&
        (!workspaces.TryGetValue(Selected, out var active) || active.ShowsGroupSidebar);

    private Rect GroupArea => new(0, 0, Math.Max(0, window.Size.Width - (GroupRail ? Design.SidebarWidth : 0)), window.Size.Height);

    private bool Fits(Tiles tree)
    {
        var area = GroupArea;
        int panels = 0;
        foreach (var view in Views(tree))
        {
            panels += view.PanelCount;
            var slot = Region(tree, view, area);
            if (slot.Width < view.MinimumTileWidth || slot.Height < 220 || panels > 6) return false;
        }
        return true;
    }

    private Tiles? CurrentTiles
    {
        get
        {
            if (Group.Length == 0 || Design.CompactFor(window) || Arrangement is not Division tree ||
                !workspaces.TryGetValue(Selected, out var active) || active.Page == "settings" ||
                !Views(tree).Contains(active) || !Views(tree).All(v => members.Contains(v.HostId)) ||
                !Fits(tree)) return null;
            return tree;
        }
    }

    private bool SharesArea(Workspace host) => CurrentTiles is { } tiles && Views(tiles).Contains(host);

    internal bool AtTopCorner(Workspace host, bool right)
    {
        Tiles? tree = EnlargeMachine ? null : CurrentTiles;
        while (tree is Division split) tree = right && !split.Vertical ? split.Second : split.First;
        return tree is not Tile tile || tile.Host == host;
    }

    internal bool Enlarged(Workspace host) => EnlargeMachine && SharesArea(host) && Selected == host.HostId;
    internal float? GroupWidth(Workspace host) => CurrentTiles is { } tree && Views(tree).Contains(host)
        ? Region(tree, host, GroupArea).Width : null;
    internal int PanelLimit(Workspace host) => CurrentTiles is { } tree
        ? 6 - Views(tree).Where(view => view != host).Sum(view => view.PanelCount) : 6;

    internal Workspace? NextClient(Workspace host, int direction)
    {
        if (EnlargeMachine || CurrentTiles is not { } tree) return null;
        var clients = Views(tree).ToList();
        int here = clients.IndexOf(host);
        if (here < 0) return null;
        var next = clients[(here + direction + clients.Count) % clients.Count];
        SelectGroupHost(next.HostId);
        return next;
    }

    private bool IsClientVisible(string id) => !Choosing && (Selected == id || !EnlargeMachine &&
        CurrentTiles is { } tree && Views(tree).Any(view => view.HostId == id));

    internal void ActivateClient(Workspace host)
    {
        if (Selected != host.HostId && SharesArea(host)) SelectGroupHost(host.HostId);
    }

    internal void ToggleClientZoom(Workspace host)
    {
        ActivateClient(host);
        EnlargeMachine = !EnlargeMachine;
    }

    internal void CloseClient(Workspace host, bool others)
    {
        if (Arrangement == null) return;
        var remaining = others ? new Tile(host) : Replace(Arrangement, host, null);
        EnlargeMachine = false;
        Arrangement = remaining is Division ? remaining : null;
        if (remaining != null) SelectGroupHost(Views(remaining).First().HostId);
    }

    internal bool DropClient(Workspace target, Workspace source, Workspace.Landing side, bool commit)
    {
        if (Group.Length == 0 || Choosing || !members.Contains(source.HostId) || !members.Contains(target.HostId) ||
            workspaces.GetValueOrDefault(source.HostId) != source || workspaces.GetValueOrDefault(target.HostId) != target ||
            Enlarged(target) || !IsClientVisible(target.HostId) || IsClientVisible(source.HostId)) return false;
        var outgoing = new Tile(target);
        var incoming = new Tile(source);
        Tiles at = side switch
        {
            Workspace.Landing.Center => incoming,
            Workspace.Landing.Left or Workspace.Landing.Top => new Division(incoming, outgoing, side == Workspace.Landing.Top),
            _ => new Division(outgoing, incoming, side == Workspace.Landing.Bottom)
        };
        var next = CurrentTiles is { } tree ? Replace(tree, target, at)! : at;
        if (next is Division && !Fits(next)) return false;
        if (commit)
        {
            Arrangement = next is Division ? next : null;
            EnlargeMachine = false;
            SelectGroupHost(source.HostId);
        }
        return true;
    }

    private Node ClientSurface()
    {
        var clients = For(() => open, id => id, id =>
        {
            var view = WorkspaceFor(id);
            return view.Visible(() => IsClientVisible(id)).OnPointerPressed(_ => ActivateClient(view))
                .OnKeyDown(_ => ActivateClient(view));
        });
        var deck = new ClientDeck(clients);
        Effect.Start(() => deck.SetArrangement(EnlargeMachine ? null : CurrentTiles));
        return deck.Grow();
    }

    private sealed class ClientDeck : Layout
    {
        private Tiles? arrangement;
        internal ClientDeck(Node clients) => AddChild(clients);
        internal void SetArrangement(Tiles? next)
        {
            if (arrangement == next) return;
            arrangement = next;
            InvalidateLayout();
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var area = new Rect(0, 0, constraints.MaxWidth, constraints.MaxHeight);
            for (int i = 0; i < children.Count; i++)
            {
                var child = children[i];
                var box = arrangement != null && children.Count > 1 && child.Node is Workspace view
                    ? Region(arrangement, view, area) : area;
                child.Measure(Constraints.Tight(box.Size));
                child.Place(box.X, box.Y);
            }
            return area.Size;
        }
    }
}
