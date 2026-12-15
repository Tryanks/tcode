using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;

namespace Tcode;

public sealed partial class Workspace
{
    private void GoBack(Pane slot, int delta)
    {
        for (int i = slot.Cursor + delta; i >= 0 && i < slot.History.Count; i += delta)
        {
            string id = slot.History[i];
            if (ThreadMeta(id) == null) continue;
            slot.Cursor = i;
            SelectPaneSession(id, slot);
            return;
        }
    }

    private PaneLayout PresetLayout(int count, Pane active, Func<Pane> waiting)
    {
        if (count == 1) return active;
        var slots = PaneList.Where(p => p != active).Prepend(active).Take(count).ToList();
        while (slots.Count < count) slots.Add(waiting());
        return count switch
        {
            2 => new Split(slots[0], slots[1], false),
            3 => new Split(slots[0], new Split(slots[1], slots[2], true), false),
            _ => new Split(new Split(slots[0], slots[2], true), new Split(slots[1], slots[3], true), false)
        };
    }

    private bool CanPreset(int count, Pane active) => (count > 1 || PaneList.Count() > 1) &&
        FitsPaneLayout(PresetLayout(count, active, () => WaitingPane));

    private void Preset(int count)
    {
        if (!CanPreset(count, ActivePane)) return;
        if (count == 1) { CloseActivePane(true); return; }
        layout = PresetLayout(count, ActivePane, () => new Pane(++nextPaneId, new Replica()));
        if (!PaneList.Any(p => p.Id == 0) && SessionId.Length != 0) SelectThisPane("");
        PaneZoom = false;
        Page = "chat";
        PaneRevision++;
    }

    private bool CanSpread(Pane lead) => lead.Thread.SessionId.Length > 0 && CanPreset(2, lead) &&
        Common.Sessions.Values.Any(meta => (string?)meta["parent_session_id"] == lead.Thread.SessionId && meta["archived_at"] == null);

    private async Task SpreadThreads()
    {
        var lead = ActivePane;
        string id = lead.Thread.SessionId;
        if (id.Length == 0) return;
        var response = await Query("thread_family", SessionFields(id));
        if (lead.Thread.SessionId != id || response?["content"]?["sessions"] is not JsonArray family) return;
        var children = family.OfType<JsonNode>().Where(m => (string?)m["parent_session_id"] == id).Select(m => m["id"]!.ToString()).Take(5).ToList();
        if (children.Count == 0) return;
        var participants = new List<Pane> { lead };
        foreach (var child in children)
        {
            var slot = PaneList.FirstOrDefault(p => p.Thread.SessionId == child);
            if (slot == null) { slot = new Pane(++nextPaneId, new Replica()); slot.Thread.Select(child); }
            participants.Add(slot);
        }
        PaneLayout Stack(IEnumerable<Pane> stack) => stack.Select(p => (PaneLayout)p).Aggregate((a, b) => new Split(a, b, true));
        int left = (participants.Count + 1) / 2;
        var next = new Split(Stack(participants.Take(left)), Stack(participants.Skip(left)), false);
        if (!FitsPaneLayout(next)) return;
        layout = next;
        if (!PaneList.Any(p => p.Id == 0) && SessionId.Length != 0) SelectThisPane("");
        PaneZoom = false;
        Page = "chat";
        PaneRevision++;
    }

    private Pane? Neighbor(NamedKey direction)
    {
        var current = ActivePane;
        if (current.Surface == null) return null;
        static (float X, float Y) Center(Rect r) => (r.X + r.Width / 2, r.Y + r.Height / 2);
        var center = Center(current.Surface.BoundsInWindow);
        bool horizontal = direction is NamedKey.ArrowLeft or NamedKey.ArrowRight;
        int sign = direction is NamedKey.ArrowLeft or NamedKey.ArrowUp ? -1 : 1;
        return PaneList.Where(p => p != current && p.Surface?.IsMounted == true)
            .Select(p =>
            {
                var target = Center(p.Surface!.BoundsInWindow);
                float dx = target.X - center.X, dy = target.Y - center.Y;
                return (Pane: p, Forward: (horizontal ? dx : dy) * sign, Offset: Math.Abs(horizontal ? dy : dx));
            })
            .Where(t => t.Forward > 0 && t.Offset <= t.Forward)
            .OrderBy(t => t.Offset).ThenBy(t => t.Forward).Select(t => t.Pane).FirstOrDefault();
    }

    private static void SetThread(Pane pane, string id, bool newlyCreated = false)
    {
        if (pane.View != null) pane.View.SelectThisPane(id, newlyCreated);
        else pane.Thread.Select(id);
    }

    private void PositionPane(NamedKey direction, bool swap, bool move)
    {
        var current = ActivePane;
        if (Neighbor(direction) is not { } other) return;
        if (swap || move)
        {
            var id = current.Thread.SessionId;
            string next = swap ? other.Thread.SessionId : "";
            SetThread(current, "");
            SetThread(other, "");
            SetThread(current, next);
            SetThread(other, id);
        }
        ActivePaneId = other.Id;
        Page = "chat";
        other.FocusTarget?.Focus();
    }

    private void PaneShortcut(KeyEventArgs e)
    {
        if (MigrationState.Length > 0) return;
        if (e.Handled || Page is "settings" or "palette" or "family" or "settled") return;
        var mod = KeyModifiers.Primary;
        var chords = mod | KeyModifiers.Alt;
        if (e.Matches(new KeyChord('d', mod))) SplitActivePane(false);
        else if (e.Matches(new KeyChord('d', mod | KeyModifiers.Shift))) SplitActivePane(true);
        else if (e.Matches(new KeyChord('w', mod | KeyModifiers.Shift))) CloseActivePane(false);
        else if (e.Matches(new KeyChord('w', chords))) CloseActivePane(true);
        else if (e.Matches(new KeyChord(Key.Enter, mod | KeyModifiers.Shift)) && PaneList.Skip(1).Any()) PaneZoom = !PaneZoom;
        else if (e.Matches(new KeyChord(']', chords))) FocusNextPane(1);
        else if (e.Matches(new KeyChord('[', chords))) FocusNextPane(-1);
        else if (e.Key.Named is NamedKey.ArrowLeft or NamedKey.ArrowRight or NamedKey.ArrowUp or NamedKey.ArrowDown)
        {
            if (e.Matches(new KeyChord(e.Key, chords))) PositionPane(e.Key.Named, false, false);
            else if (e.Matches(new KeyChord(e.Key, chords | KeyModifiers.Shift))) PositionPane(e.Key.Named, true, false);
            else if (e.Matches(new KeyChord(e.Key, OperatingSystem.IsMacOS() ? mod | KeyModifiers.Control : KeyModifiers.Alt)))
                PositionPane(e.Key.Named, false, true);
            else return;
        }
        else
        {
            for (int i = 1; i <= 5; i++)
            {
                if (!e.Matches(new KeyChord((char)('0' + i), chords))) continue;
                if (i == 5) _ = SpreadThreads(); else Preset(i);
                e.Handled = true;
                return;
            }
            return;
        }
        e.Handled = true;
    }
}
