using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Computer;

internal readonly record struct Bounds(double X, double Y, double W, double H)
{
    public bool HasArea => W > 0 && H > 0 && double.IsFinite(X + Y + W + H);
    public ScreenPoint Center => new(X + W / 2, Y + H / 2);
    public bool Contains(ScreenPoint p) => HasArea && p.X >= X && p.Y >= Y && p.X < X + W && p.Y < Y + H;
    public bool Intersects(Bounds other) => HasArea && other.HasArea &&
        other.X < X + W && other.X + other.W > X && other.Y < Y + H && other.Y + other.H > Y;
    public JsonObject ToJson() => new() { ["x"] = X, ["y"] = Y, ["w"] = W, ["h"] = H };
    public override string ToString() => FormattableString.Invariant($"({X:0},{Y:0},{W:0},{H:0})");
}

internal readonly record struct ScreenPoint(double X, double Y);

internal sealed record WindowRoot(int Pid, nint Window, string Kind, string App, string Bundle, string Title,
    Bounds Frame, string Ref = "")
{
    public (int, nint) Identity => (Pid, Window);
    public override string ToString() =>
        $"{Ref} {Kind} app={UiNode.Quote(App)} bundle_id={UiNode.Quote(Bundle)} pid={Pid} title={UiNode.Quote(Title)} window_id={Window} frame={Frame}";

    public bool Matches(JsonObject filter)
    {
        static bool Has(string value, string? term) => term == null || value.Contains(term, StringComparison.OrdinalIgnoreCase);
        var text = Text(filter["text"]);
        return (Has(App, text) || Has(Title, text) || Has(Bundle, text)) && Has(App, Text(filter["app"])) &&
            Has(Bundle, Text(filter["bundle_id"])) && Number(filter["pid"], Pid) == Pid &&
            (Text(filter["kind"]) is not string kind || kind == Kind);
    }
}

internal sealed class UiNode(string role, Bounds frame)
{
    public const int MaxNodes = 3000;
    public const int MaxDepth = 64;
    public const int MaxChildren = 500;
    public string Id { get; set; } = "";
    public int[] Path { get; set; } = [];
    public int? NativeIndex { get; init; }
    public string Role { get; } = Canonical(role);
    public Bounds Frame { get; } = frame;
    public string Title { get; init; } = "";
    public string Value { get; init; } = "";
    public string Description { get; init; } = "";
    public string[] Actions { get; init; } = [];
    public bool Enabled { get; init; } = true;
    public bool Focused { get; init; }
    public bool Protected { get; init; }
    public string? ChildrenError { get; set; }
    public bool ChildrenOmitted { get; set; }
    public List<UiNode> Children { get; } = [];
    public string Content => string.Join('\n', new[] { Value, Title, Description }.Where(v => v.Length > 0).Distinct());
    public bool HasText => !string.IsNullOrWhiteSpace(Title) || !string.IsNullOrWhiteSpace(Value) ||
        !string.IsNullOrWhiteSpace(Description);
    public bool Interactive => Actions.Length > 0 || Role is "button" or "text_field" or "text_area" or "search_field"
        or "link" or "menu" or "menu_item" or "checkbox" or "check_box" or "radio_button" or "combo_box" or
        "pop_up_button" or "slider" or "incrementor" or "tab";
    public bool Collapsible => !Interactive && Title.Length == 0 && Value.Length == 0 &&
        Role is "group" or "unknown" or "layout_area" or "scroll_area" or "split_group";
    public (string, string) Signature => (Role, Title.Trim().ToLowerInvariant());

    public static string Canonical(string role)
    {
        string source = role.Trim();
        if (source.StartsWith("AX", StringComparison.Ordinal)) source = source[2..];
        var result = new StringBuilder();
        foreach (char value in source)
        {
            if (char.IsAsciiLetterUpper(value) && result.Length > 0) result.Append('_');
            result.Append(char.ToLowerInvariant(value));
        }
        return result.Length > 0 ? result.ToString() : "unknown";
    }

    public static string Quote(string text, int limit = 1024)
    {
        if (text.Length > limit)
        {
            if (limit > 0 && char.IsHighSurrogate(text[limit - 1])) limit--;
            text = text[..limit] + "…";
        }
        return "\"" + text.Replace("\\", "\\\\").Replace("\"", "\\\"")
            .Replace("\r", "\\r").Replace("\n", "\\n").Replace("\t", "\\t") + "\"";
    }

    public string Line(int indent = 0)
    {
        var line = new StringBuilder().Append(' ', 2 * indent).Append(Id).Append(' ').Append(Role);
        if (Title.Length > 0) line.Append(' ').Append(Quote(Title, 240));
        if (Value.Length > 0 && Value != Title) line.Append(" value=").Append(Quote(Value, 320));
        if (Actions.Length > 0) line.Append(" [").AppendJoin(',', Actions).Append(']');
        if (!Enabled) line.Append(" disabled");
        if (Focused) line.Append(" focused");
        if (ChildrenError != null) line.Append(" children_unreadable=").Append(Quote(ChildrenError, 240));
        if (ChildrenOmitted) line.Append(" children_omitted");
        return line.ToString();
    }

    public JsonObject Inspect(string state) => new()
    {
        ["state_id"] = state, ["ref"] = Id, ["role"] = Role, ["title"] = Title, ["value"] = Value,
        ["description"] = Description, ["frame"] = Frame.ToJson(), ["actions"] = TextList(Actions),
        ["enabled"] = Enabled, ["focused"] = Focused, ["child_count"] = Children.Count,
        ["children_error"] = ChildrenError, ["children_omitted"] = ChildrenOmitted
    };

    public IEnumerable<UiNode> Descendants()
    {
        yield return this;
        foreach (var child in Children)
            foreach (var node in child.Descendants()) yield return node;
    }
}

internal sealed class AccessibilityTree
{
    private readonly Dictionary<string, UiNode> nodes = [];
    public UiNode Root { get; }
    public IEnumerable<UiNode> Nodes => nodes.Values;
    public bool TextSparse => Root.Frame.HasArea && Root.Frame.W * Root.Frame.H >= 20_000 &&
        Nodes.Skip(1).Count(node => node.HasText) < 3;
    public int Count => nodes.Count;

    public AccessibilityTree(UiNode root, AccessibilityTree? previous = null)
    {
        Root = root;
        var prior = previous?.Nodes.ToArray() ?? [];
        var byPath = prior.ToDictionary(node => string.Join('.', node.Path));
        var byName = prior.ToLookup(node => node.Signature);
        int next = prior.Select(n => int.Parse(n.Id.AsSpan(2), CultureInfo.InvariantCulture)).DefaultIfEmpty().Max() + 1;
        void Assign(UiNode node, int[] path)
        {
            node.Path = path;
            var key = node.Signature;
            var same = byPath.GetValueOrDefault(string.Join('.', path));
            string? keep = null;
            if (same != null && same.Signature == key && !nodes.ContainsKey(same.Id)) keep = same.Id;
            else
            {
                var options = byName[key].Where(candidate => !nodes.ContainsKey(candidate.Id)).Take(2).ToArray();
                if (options.Length == 1) keep = options[0].Id;
            }
            node.Id = keep ?? $"@e{next++}";
            nodes.Add(node.Id, node);
            for (var i = 0; i < node.Children.Count; i++)
            {
                var child = node.Children[i];
                Assign(child, [.. path, child.NativeIndex ?? i]);
            }
        }
        Assign(root, []);
    }

    public UiNode Element(string id) => nodes.GetValueOrDefault(id) ??
        throw new ProtocolException("unknown_element", $"Element {id} is not in this state. Observe the window again.");

    public bool Matches(JsonObject condition)
    {
        var scope = Text(condition["scope_ref"]) is string parent ? nodes.GetValueOrDefault(parent) : Root;
        var role = Text(condition["role"]) is string kind ? UiNode.Canonical(kind) : null;
        var text = Text(condition["text"]);
        var value = Text(condition["value"]);
        var id = Text(condition["ref"]);
        bool found = scope != null && scope.Descendants().Any(node => (id == null || id == node.Id) &&
            (role == null || node.Role == role) && (text == null || node.Content.Contains(text, StringComparison.OrdinalIgnoreCase)) &&
            (value == null || node.Value.Contains(value, StringComparison.OrdinalIgnoreCase)));
        return Text(condition["until"]) == "absent" ? !found : found;
    }

    public string Folded()
    {
        const int limit = 500;
        var lines = new List<string>();
        void Add(UiNode node, int depth)
        {
            if (lines.Count == limit) return;
            if (node != Root && node.Collapsible && node.Children.Count == 1) { Add(node.Children[0], depth); return; }
            lines.Add(node.Line(depth));
            if (depth < 7)
            {
                foreach (var child in node.Children) Add(child, depth + 1);
                return;
            }
            int mark = lines.Count;
            foreach (var child in node.Descendants().Skip(1).Where(n => n.Interactive).Take(limit - lines.Count))
                lines.Add(child.Line(depth + 1));
            if (mark == lines.Count && node.Children.Count > 0 && lines.Count < limit)
                lines.Add(new string(' ', (depth + 1) * 2) + $"… {node.Descendants().Count() - 1} descendants folded");
        }
        Add(Root, 0);
        if (lines.Count == limit) lines.Add("… outline capped. Use search_ui or expand_ui.");
        return string.Join('\n', lines);
    }

    public string Expanded(string id, int depth)
    {
        var selected = Element(id);
        var lines = new List<string>();
        foreach (var node in Nodes)
        {
            if (selected.Path.AsSpan().StartsWith(node.Path) ||
                node.Path.Length <= selected.Path.Length + depth && node.Path.AsSpan().StartsWith(selected.Path))
                lines.Add(node.Line(node.Path.Length));
            if (lines.Count >= 1000) { lines.Add("… expansion capped. Narrow the depth or use search_ui."); break; }
        }
        return string.Join('\n', lines);
    }

    public (double Confidence, string Text) Diff(AccessibilityTree previous)
    {
        int added = 0, changed = 0, removed = 0;
        var lines = new List<string>();
        foreach (var (id, node) in nodes)
        {
            if (!previous.nodes.TryGetValue(id, out var old)) { added++; lines.Add("+ " + node.Line()); }
            else if (old.Value != node.Value || old.Description != node.Description || old.Enabled != node.Enabled ||
                old.Focused != node.Focused || old.Title != node.Title || old.Frame != node.Frame)
            {
                changed++;
                lines.Add("~ " + node.Line());
            }
        }
        foreach (var (id, node) in previous.nodes)
            if (!nodes.ContainsKey(id)) { removed++; lines.Add("- " + node.Line()); }
        var confidence = (double)(Count - added) / Math.Max(Count, previous.Count);
        if (Root.Signature != previous.Root.Signature || confidence < 0.55)
            return (confidence, "successor full view:\n" + Folded());
        string summary = FormattableString.Invariant($"diff: +{added} ~{changed} -{removed} (match confidence {100 * confidence:0}%)");
        return (confidence, lines.Count == 0 ? summary : summary + '\n' + string.Join('\n', lines));
    }
}
