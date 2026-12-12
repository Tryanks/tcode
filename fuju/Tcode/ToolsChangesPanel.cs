using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly ColorToken AddedBand = ColorToken.Define(Color.Argb(0x2126AC47), Color.Argb(0x282CA34A));
    private static readonly ColorToken RemovedBand = ColorToken.Define(Color.Argb(0x1DF04444), Color.Argb(0x28EB5056));
    private readonly HashSet<string> foldedFiles = new(StringComparer.Ordinal);
    private readonly HashSet<string> expandedGaps = new(StringComparer.Ordinal);
    private string scopePick = "";
    private bool requestedDiff;
    [State] private partial bool ShowInvisibles { get; set; }

    private void ResetDiffSurface()
    {
        scopePick = "";
        requestedDiff = false;
        foldedFiles.Clear();
        expandedGaps.Clear();
    }

    private sealed record TurnPatch(string Id, int Number, JsonArray Files, bool Partial, long? Ended = null);

    private List<TurnPatch> ToolTurns()
    {
        var turns = new List<TurnPatch>();
        var ids = new List<string>();
        var ended = new Dictionary<string, long>();
        foreach (var row in Records)
        {
            var entry = row["event"];
            string id = ToolString(entry, "turn_id");
            if (id.Length == 0) continue;
            var kind = ToolString(entry, "type");
            if (kind == "turn_completed")
            {
                if ((long?)row["ts"] is long time) ended[id] = time;
                continue;
            }
            if (kind is not ("turn_started" or "turn_changes_updated")) continue;
            if (!ids.Contains(id)) ids.Add(id);
            if (kind != "turn_changes_updated" || entry?["changes"] is not JsonArray files || files.Count == 0) continue;
            var changed = new TurnPatch(id, ids.IndexOf(id) + 1, files, ToolString(entry, "completeness") == "partial");
            int index = turns.FindIndex(t => t.Id == id);
            if (index < 0) turns.Add(changed); else turns[index] = changed;
        }
        for (int i = 0; i < turns.Count; i++)
            if (ended.TryGetValue(turns[i].Id, out long time)) turns[i] = turns[i] with { Ended = time };
        return turns;
    }

    private string ScopeLabel(TurnPatch? turn) => turn != null
        ? L("diff.turn").Replace("%{count}", turn.Number.ToString())
        : L(BranchDiff ? "diff.branch_changes" : "diff.working_tree");

    private void ChooseScope(string key, string? branch = null)
    {
        scopePick = key;
        BranchDiff = key == "branch";
        if (branch != null) DiffBase = branch;
        foldedFiles.Clear();
        expandedGaps.Clear();
        DiscardDiff();
        requestedDiff = key is "branch" or "working_tree";
        if (requestedDiff) _ = LoadDiff();
    }

    private Node GitView(bool webCover = false) => Dynamic(() =>
    {
        _ = DiffVersion;
        _ = Revision;
        var turns = ToolTurns();
        var turn = scopePick.Length == 0 ? turns.LastOrDefault() : turns.FirstOrDefault(t => t.Id == scopePick);
        if (turn == null && !requestedDiff && !string.IsNullOrEmpty((string?)SessionStatus?["cwd"] ?? (string?)SessionMeta?["cwd"]))
        {
            requestedDiff = true;
            AppWindow.Current.Post(() => _ = LoadDiff());
        }

        var items = new List<MenuEntry>
        {
            MenuFlyoutItem(L("diff.working_tree"), () => ChooseScope("working_tree")),
            MenuFlyoutItem(L("diff.branch_changes"), () => ChooseScope("branch")),
        };
        foreach (var value in ToolItems(gitDiff?["branches"]))
        {
            string branch = value.ToString();
            items.Add(MenuFlyoutItem(L("diff.base_branch").Replace("%{branch}", branch), () => ChooseScope("branch", branch)));
        }
        foreach (var choice in turns.AsEnumerable().Reverse())
            items.Add(MenuFlyoutItem(ScopeLabel(choice), () => ChooseScope(choice.Id)));
        string label = ScopeLabel(turn);
        var scope = Row(Text(label).FontSize(webCover ? 14 : 13).Color(Design.Ink), Design.Icon("chevron-down", 12))
            .AlignItems(Align.Center).Padding(webCover ? 12 : 10, 2).Height(32).Gap(8).CornerRadius(9).Border(1, Design.Border).Hover(s => s.Background(Design.Hover))
            .MenuFlyout(items.ToArray()).AccessibleName(L("diff.scope_menu")).TestId("diff-scope");
        var bar = Row(scope, Spacer().Grow(),
            Design.IconButton(SplitDiff ? "rows-2" : "columns-2", L(SplitDiff ? "diff.unified_view" : "diff.split_view"), () => SplitDiff = !SplitDiff, 15),
            Design.IconButton("menu", L("diff.toggle_wrap"), () => WrapDiff = !WrapDiff, 15),
            Design.IconButton(IgnoreWhitespace ? "eye-off" : "eye", L("diff.toggle_whitespace"), () =>
            {
                IgnoreWhitespace = !IgnoreWhitespace;
                if (turn == null) _ = LoadDiff();
            }, 15),
            Design.IconButton("case-sensitive", L("diff.toggle_invisibles"), () => ShowInvisibles = !ShowInvisibles, 15))
            .AlignItems(Align.Center).Height(40).Padding(8, 0).Gap(1);
        JsonNode? files = turn?.Files ?? gitDiff?["changes"];
        var content = Column(bar).AlignItems(Align.Stretch).Grow();
        if (turn == null && gitDiff is { } current && ToolString(current, "error") is { Length: > 0 } error)
            content.Add(Text(error).Color(Design.Muted).Wrap().Padding(12));
        if (turn == null && ToolBool(gitDiff, "truncated"))
            content.Add(Text(L("diff.truncated")).Color(Design.Muted).Wrap().Padding(12));
        var rows = MakeDiffRows(ToolItems(files), turn == null ? gitDiff?["texts"] : null);
        if (rows.Count > 0)
            content.Add(List(() => rows, row => row.Key, row => PaintDiffRow(row, turn)).Gap(0).Grow().TestId("diff-file-list"));
        else content.Add(ToolEmpty("file", turn == null && gitDiff == null ? "diff.loading" : "diff.empty"));
        return content;
    });

    private sealed record PatchRow(string Key, string Type, JsonNode File, string FileName,
        UnifiedDiff.Line? Left = null, UnifiedDiff.Line? Right = null, int Added = 0, int Removed = 0,
        int Count = 0, bool Expandable = false);

    private List<PatchRow> MakeDiffRows(IEnumerable<JsonNode> files, JsonNode? texts, ISet<string>? collapsed = null, bool hideWhitespace = false)
    {
        var result = new List<PatchRow>();
        int fileIndex = 0;
        foreach (var file in files)
        {
            string path = ToolString(file, "path");
            string cwd = ((string?)SessionMeta?["cwd"] ?? "").Replace('\\', '/').TrimEnd('/');
            string name = path.Replace('\\', '/');
            if (cwd.Length > 0 && name.StartsWith(cwd + "/", StringComparison.Ordinal)) name = name[(cwd.Length + 1)..];
            var diff = new UnifiedDiff(FilePatch(file));
            var code = diff.Lines.Where(l => l.Old.HasValue || l.New.HasValue).ToList();
            result.Add(new(path, "file", file, name, Added: code.Count(l => l.Old == null), Removed: code.Count(l => l.New == null)));
            if (hideWhitespace) code = UnifiedDiff.WithoutWhitespaceChanges(code);
            var fileText = texts is JsonArray array && fileIndex < array.Count ? array[fileIndex] : null;
            fileIndex++;
            if ((collapsed ?? foldedFiles).Contains(path)) continue;
            int oldLine = 0, newLine = 0, hunk = -1, ordinal = 0;
            string[]? oldText = (fileText?["old"]?.ToString())?.Split('\n');
            string[]? newText = (fileText?["new"]?.ToString())?.Split('\n');
            string RowKey() => $"{path}\0{ordinal++}";
            if (code.Count == 0)
            {
                result.Add(new(RowKey(), "no_text", file, name));
                continue;
            }
            for (int i = 0; i < code.Count;)
            {
                var line = code[i];
                if (line.Hunk != hunk)
                {
                    hunk = line.Hunk;
                    int count = line.Old is int old ? old - oldLine - 1 : (line.New ?? 0) - newLine - 1;
                    if (count == 0 && diff.Lines.FirstOrDefault(item => item.Hunk == hunk && item.Marker == '@') is { } header)
                        result.Add(new(RowKey(), "hunk", file, name, header));
                    if (count > 0)
                    {
                        string id = $"{path}\0gap:{hunk}";
                        bool available = newText != null && newLine + count <= newText.Length ||
                            oldText != null && oldLine + count <= oldText.Length;
                        result.Add(new(id, "gap", file, name, Count: count, Expandable: available));
                        if (available && expandedGaps.Contains(id))
                            for (int n = 0; n < count; n++)
                            {
                                string text = newText != null && newLine + n < newText.Length ? newText[newLine + n] : oldText![oldLine + n];
                                var context = new UnifiedDiff.Line(" " + text, ' ', oldLine + n + 1, newLine + n + 1, hunk);
                                result.Add(new(RowKey(), "line", file, name, context, context));
                            }
                        oldLine += count;
                        newLine += count;
                    }
                }
                if (line.Old.HasValue != line.New.HasValue)
                {
                    int start = i;
                    var removed = new List<UnifiedDiff.Line>();
                    var added = new List<UnifiedDiff.Line>();
                    while (i < code.Count && code[i].Hunk == hunk && code[i].Old.HasValue != code[i].New.HasValue)
                    {
                        var item = code[i++];
                        if (item.Old is int previous) { removed.Add(item); oldLine = previous; }
                        if (item.New is int next) { added.Add(item); newLine = next; }
                    }
                    for (int n = 0; n < Math.Min(removed.Count, added.Count); n++)
                    {
                        removed[n].Counterpart = added[n].Text;
                        added[n].Counterpart = removed[n].Text;
                    }
                    if (SplitDiff)
                    {
                        for (int n = 0; n < Math.Max(removed.Count, added.Count); n++)
                            result.Add(new(RowKey(), "line", file, name, n < removed.Count ? removed[n] : null, n < added.Count ? added[n] : null));
                    }
                    else
                    {
                        for (int n = start; n < i; n++)
                            result.Add(new(RowKey(), "line", file, name, code[n], code[n]));
                    }
                }
                else
                {
                    i++;
                    result.Add(new(RowKey(), "line", file, name, line, line));
                    if (line.Old is int previous) oldLine = previous;
                    if (line.New is int next) newLine = next;
                }
            }
        }
        return result;
    }

    private static string FilePatch(JsonNode file) => (string?)file["diff"]
        ?? (ToolString(file["patch"], "type") == "hunks" ? ToolString(file["patch"], "content") : "");

    private Node PaintDiffRow(PatchRow row, TurnPatch? turn, JsonNode? pullRequest = null)
    {
        if (row.Type == "file")
        {
            var header = Row(Design.Icon("file", 14), Text(row.FileName).FontSize(13).FontWeight(500).Color(Design.Ink).Grow(),
                Text("+" + row.Added).FontSize(12).Color(Design.Positive),
                Text("−" + row.Removed).FontSize(12).Color(Design.Negative)).Gap(6).Height(34).Padding(12, 0)
                .AlignItems(Align.Center).Background(Design.Secondary).CornerRadius(10);
            return header.Clickable(() =>
            {
                if (!foldedFiles.Add(row.Key)) foldedFiles.Remove(row.Key);
                DiffVersion++;
            }).AccessibleName(row.FileName).TestId("diff-file-" + row.FileName);
        }
        if (row.Type == "hunk") return Text(row.Left!.Text).Font(Design.Mono).FontSize(12).Color(Design.Muted).Padding(12, 2).Height(23);
        if (row.Type == "gap")
        {
            var band = Row(Text(L("diff.unmodified_lines").Replace("%{count}", row.Count.ToString())).FontSize(12).Color(Design.Muted))
                .AlignItems(Align.Center).Padding(12, 0).Height(23).Background(Design.Secondary);
            return row.Expandable ? band.Clickable(() =>
            {
                if (!expandedGaps.Add(row.Key)) expandedGaps.Remove(row.Key);
                DiffVersion++;
            }).ToolTip(L("diff.expand_gap_all")) : band;
        }
        if (row.Type == "no_text") return Text(L("diff.no_text")).FontSize(13).Color(Design.Muted).Padding(12, 3);
        if (SplitDiff) return Row(PatchCell(row.Left, true), PatchCell(row.Right, false)).AlignItems(Align.Stretch);
        return PatchCell(row.Left, null);

        Node PatchCell(UnifiedDiff.Line? line, bool? old)
        {
            var cell = Row().MinHeight(21).AlignItems(Align.Center).Grow();
            if (line == null) return cell;
            var added = line.Old == null;
            var removed = line.New == null;
            if (added || removed)
            {
                cell.Background(added ? AddedBand : RemovedBand);
                cell.Add(Spacer().Width(2).AlignSelf(Align.Stretch).Background(added ? Design.Positive : Design.Negative));
            }
            else cell.Add(Spacer().Width(2));
            void Number(int? number) => cell.Add(Text(number?.ToString() ?? "").Font(Design.Mono).FontSize(11)
                .Color(Design.Muted).TextAlign(TextAlignment.End).Width(44).Padding(0, 0, 8, 0));
            if (old != false) Number(line.Old);
            if (old != true) Number(line.New);
            var syntax = diffColors.GetValue(row.File, key => new FileColors(key));
            cell.Add(syntax.Line(row.FileName, line, old == true || line.New == null, WrapDiff, ShowInvisibles, Unmounted));
            if (!ViewOnly && pullRequest != null)
            {
                bool baseLine = line.Old != null && (line.New == null || old == true);
                int? number = baseLine ? line.Old : line.New;
                cell.ContextMenu(MenuFlyoutItem(L("pull_requests.review.add_review_comment"), WindowMenuAnchor.Action(window,
                    () => _ = PrLineComment(pullRequest, row.File, FilePatch(row.File), baseLine, number))));
            }
            else if (!ViewOnly) cell.ContextMenu(MenuFlyoutItem(L("diff.add_comment"), () =>
                _ = CommentOnDiff(ToolString(row.File, "path"), new UnifiedDiff(ToolString(row.File, "diff")),
                    line.Old != null && (line.New == null || old == true), old == true ? line.Old : line.New ?? line.Old,
                    turn == null ? null : $"turn:{turn.Number}", turn == null ? null : $"Turn {turn.Number}")));
            return cell;
        }
    }
}
