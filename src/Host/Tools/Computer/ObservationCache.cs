using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Computer;

internal sealed record DesktopObservation(string Id, WindowRoot Window, AccessibilityTree Tree, string Summary)
{
    public string Render(string? warning)
    {
        var text = new StringBuilder($"state_id: {Id}\nroot: {Window.Ref} app={UiNode.Quote(Window.App)} title={UiNode.Quote(Window.Title)}");
        text.Append($"\nelements: {Tree.Count} interactive: {Tree.Nodes.Count(node => node.Interactive)}");
        if (Tree.TextSparse) text.Append("\ntext_sparse: true");
        if (warning != null) text.Append("\nwarning: ").Append(warning);
        return text.Append('\n').Append(Tree.Folded()).Append("\n\n").Append(Summary).ToString();
    }

    public string Search(string? query, string? role)
    {
        query = query?.Trim().ToLowerInvariant();
        role = role == null ? null : UiNode.Canonical(role);
        int Rank(UiNode node) => string.IsNullOrEmpty(query) ? 1 :
            Math.Max(Score(node.Title, query, 30), Math.Max(Score(node.Value, query, 20), Score(node.Description, query, 10)));
        var candidates = Tree.Nodes.Where(node => role == null || node.Role == role)
            .Select(node => (Node: node, Score: Rank(node))).Where(candidate => candidate.Score > 0)
            .OrderByDescending(candidate => candidate.Score).ToArray();
        int count = Math.Min(20, candidates.Length);
        var lines = new StringBuilder($"state_id: {Id}\nmatches: {candidates.Length} (showing {count})");
        foreach (var (node, score) in candidates.Take(count)) lines.Append($"\nscore={score} {node.Line()}");
        return lines.ToString();
    }

    private static int Score(string candidate, string query, int bonus)
    {
        if (candidate.Length == 0) return 0;
        var source = candidate.Trim().ToLowerInvariant();
        if (source == query) return 400 + bonus;
        if (source.StartsWith(query, StringComparison.Ordinal)) return 300 + bonus;
        if (source.Contains(query, StringComparison.Ordinal)) return 200 + bonus;
        if (query.Length is < 4 or > 128) return 0;
        int best = int.MaxValue;
        ReadOnlySpan<char> word = default;
        for (var index = 0; index < source.Length;)
        {
            if (!char.IsLetterOrDigit(source[index])) { index++; continue; }
            int start = index;
            while (index < source.Length && char.IsLetterOrDigit(source[index])) index++;
            int delta = Math.Abs(index - start - query.Length);
            if (delta >= best) continue;
            best = delta;
            word = source.AsSpan(start, index - start);
            if (delta == 0) break;
        }
        if (best > 2) return 0;
        int allowance = Math.Max(word.Length, query.Length) >= 8 ? 2 : 1;
        if (best > allowance) return 0;
        if (word.Length == query.Length)
        {
            int mismatch = word.CommonPrefixLength(query);
            if (mismatch + 1 < word.Length && word[mismatch] == query[mismatch + 1] &&
                word[mismatch + 1] == query[mismatch] && word[(mismatch + 2)..].SequenceEqual(query.AsSpan(mismatch + 2)))
                return 100 + bonus;
        }
        Span<int> row = stackalloc int[query.Length + 1];
        for (int j = 0; j <= query.Length; j++) row[j] = j;
        for (int i = 1; i <= word.Length; i++)
        {
            int diagonal = row[0];
            row[0] = i;
            for (int j = 1; j <= query.Length; j++)
            {
                int old = row[j];
                row[j] = Math.Min(diagonal + (word[i - 1] == query[j - 1] ? 0 : 1), Math.Min(row[j - 1], old) + 1);
                diagonal = old;
            }
        }
        return row[^1] <= allowance ? 100 + bonus : 0;
    }
}

internal sealed class ObservationCache
{
    private const int PageSize = 16 * 1024;
    private static long nextState, nextOutput;
    private sealed record Output(string? Owner, byte[] Bytes, int Start);
    private sealed class History
    {
        public long Sequence;
        public HashSet<string>? Initial;
        public HashSet<string>? Last;
        public Queue<string> Actions { get; } = [];
    }

    private readonly LinkedList<DesktopObservation> recent = [];
    private readonly Dictionary<(int, nint), History> history = [];
    private readonly Dictionary<string, Output> outputs = [];
    private readonly LinkedList<string> seen = [];

    public DesktopObservation Get(string state)
    {
        var entry = recent.FirstOrDefault(s => s.Id == state) ??
            throw new ProtocolException("state_evicted", $"State {state} is no longer cached. Call observe_ui again.");
        recent.Remove(entry);
        recent.AddFirst(entry);
        return entry;
    }

    public AccessibilityTree? Previous(WindowRoot window) =>
        recent.FirstOrDefault(state => state.Window.Identity == window.Identity)?.Tree;

    public DesktopObservation Save(WindowRoot window, AccessibilityTree tree, IEnumerable<string>? actions = null)
    {
        var key = window.Identity;
        if (!history.TryGetValue(key, out var log)) history[key] = log = new();
        if (actions != null)
            foreach (var action in actions)
            {
                log.Actions.Enqueue(action);
                if (log.Actions.Count > 8) log.Actions.Dequeue();
            }
        var state = new DesktopObservation($"S{Interlocked.Increment(ref nextState)}", window, tree, Describe(window, tree, log));
        recent.AddFirst(state);
        while (recent.Count > 8)
        {
            var evicted = recent.Last!.Value;
            recent.RemoveLast();
            if (Previous(evicted.Window) == null) history.Remove(evicted.Window.Identity);
        }
        return state;
    }

    private static string Label(UiNode node, bool value)
    {
        var title = ControlText.Head(node.Title, 160);
        var description = ControlText.Head(node.Description, 160);
        if (description.Length > title.Length + 8 || description.Length > 0 &&
            description.Contains(title, StringComparison.OrdinalIgnoreCase)) return description;
        if (title.Length > 0) return title;
        return value ? ControlText.Head(node.Value, 160) : description;
    }

    private static string Describe(WindowRoot window, AccessibilityTree tree, History history)
    {
        var labels = tree.Nodes.Select(n => Label(n, false)).Where(s => s != "").ToHashSet(StringComparer.OrdinalIgnoreCase);
        var text = new StringBuilder("<computer_use_harness>\n")
            .Append($"observation_sequence: {++history.Sequence}\nroot: pid={window.Pid} window_id={window.Window}\n")
            .Append("<recent_actions>\n");
        if (history.Actions.Count == 0) text.Append("none\n");
        foreach (string action in history.Actions) text.Append("- ").Append(action).Append('\n');
        text.Append("</recent_actions>\n<candidate_targets>\n");
        int targets = 0;
        foreach (var node in tree.Nodes.Where(n => n.Interactive && n.Enabled && !n.Protected))
        {
            string label = Label(node, true);
            if (label.Length == 0) continue;
            text.Append($"{node.Id} {node.Role} {UiNode.Quote(label)} frame={node.Frame}\n");
            if (++targets == 64) break;
        }
        if (targets == 0) text.Append("none\n");
        text.Append("</candidate_targets>\n");
        void Delta(string since, HashSet<string>? baseline)
        {
            text.Append($"<state_delta since=\"{since}\">\n");
            if (baseline == null) text.Append("initial observation for this root.\n");
            else if (baseline.SetEquals(labels)) text.Append("no stable label changes.\n");
            else
            {
                foreach (string label in labels.Where(s => !baseline.Contains(s)).Take(16))
                    text.Append("+ ").Append(UiNode.Quote(label)).Append('\n');
                foreach (string label in baseline.Where(s => !labels.Contains(s)).Take(16))
                    text.Append("- ").Append(UiNode.Quote(label)).Append('\n');
            }
            text.Append("</state_delta>\n");
        }
        history.Initial ??= labels;
        Delta("previous", history.Last);
        Delta("initial", history.Initial);
        history.Last = labels;
        return text.Append("</computer_use_harness>").ToString();
    }

    private string Store(string? owner, byte[] bytes, int offset)
    {
        var key = $"@o{Interlocked.Increment(ref nextOutput)}";
        outputs[key] = new(owner, bytes, offset);
        seen.AddFirst(key);
        while (seen.Count > 32)
        {
            outputs.Remove(seen.Last!.Value);
            seen.RemoveLast();
        }
        return key;
    }

    public string Bound(string? owner, string text)
    {
        if (Encoding.UTF8.GetByteCount(text) <= 48 * 1024) return text;
        byte[] bytes = Encoding.UTF8.GetBytes(text);
        int length = ControlText.Boundary(bytes, PageSize);
        string key = Store(owner, bytes, length);
        return Encoding.UTF8.GetString(bytes, 0, length) + $"\n\n[output truncated: use read_text with ref {key} and offset {length}]";
    }

    public string Page(JsonObject args)
    {
        string id = args.Required("ref");
        string? state = Text(args["state_id"]);
        byte[] data;
        var offset = Integer(args, "offset", 0, int.MaxValue, 0);
        if (id.StartsWith("@o", StringComparison.Ordinal))
        {
            if (!outputs.TryGetValue(id, out var output))
                throw new ProtocolException("unknown_output", "This continuation expired. Repeat the original query.");
            if (state != null && state != output.Owner)
                throw new ProtocolException("wrong_state", "The continuation does not belong to this state.");
            seen.Remove(id);
            seen.AddFirst(id);
            state = output.Owner;
            data = output.Bytes;
            if (args["offset"] is null) offset = output.Start;
        }
        else
        {
            if (state == null || !id.StartsWith("@e", StringComparison.Ordinal))
                throw new ProtocolException("invalid_argument", "Use an element ref with its state_id, or a continuation ref.");
            data = Encoding.UTF8.GetBytes(Get(state).Tree.Element(id).Content);
        }
        if (offset > data.Length || offset != ControlText.Boundary(data, offset))
            throw new ProtocolException("invalid_offset", "Choose a byte offset on a UTF-8 character boundary.");
        int end = offset + ControlText.Boundary(data.AsSpan(offset), PageSize);
        bool eof = end == data.Length;
        if (!eof && id.StartsWith("@e", StringComparison.Ordinal)) id = Store(state, data, offset);
        string continuation = eof ? "eof" : $"continue with ref {id} offset {end}";
        return $"ref: {id}\nstate_id: {state ?? "none"}\noffset: {offset}\nnext_offset: {end}\ntotal_bytes: {data.Length}\neof: {eof.ToString().ToLowerInvariant()}\n" +
            continuation + "\n---\n" + Encoding.UTF8.GetString(data, offset, end - offset);
    }
}
