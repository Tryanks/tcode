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
    private readonly Dictionary<string, DiffDocument.Reveal> expandedGaps = new(StringComparer.Ordinal);
    private string scopePick = "";
    private bool requestedDiff;

    private void ResetDiffSurface()
    {
        scopePick = "";
        requestedDiff = false;
        foldedFiles.Clear();
        expandedGaps.Clear();
        diffMark.Value = null;
        pendingDiffFile = null;
    }

    private string? pendingDiffFile;
    private sealed record TurnPatch(string Id, long Number, JsonArray Files, bool Partial, long? Ended = null);

    private List<TurnPatch> ToolTurns()
    {
        var turns = new List<TurnPatch>();
        foreach (var entry in Transcript())
        {
            if (entry.Kind != "turn_changes_updated" || entry.Data["changes"] is not JsonArray { Count: > 0 } files) continue;
            long number = conversationLog.AbsoluteTurn(entry) + 1;
            string id = entry.ItemId.Length > 0 ? entry.ItemId : entry.Key;
            turns.Add(new(id, number, files, ToolString(entry.Data, "completeness") == "partial", entry.FinishedAt));
        }
        return turns;
    }

    private void OpenChange(string turn, string? path = null)
    {
        if (!IsToolOpen("diff")) OpenTool("diff");
        if (turn.Length > 0) ChooseScope(turn);
        if (path == null) return;
        pendingDiffFile = path;
        foldedFiles.Remove(path);
        DiffVersion++;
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
        diffMark.Value = null;
        pendingDiffFile = null;
        DiscardDiff();
        requestedDiff = key is "branch" or "working_tree";
        if (requestedDiff) RequestGitDiff();
    }

    private void RequestGitDiff()
    {
        if (conversationScope is { IsDisposed: false } lifetime)
            lifetime.Run(() => { _ = LoadDiff(); });
    }

    private MenuEntry[] DiffScopes()
    {
        string session = SessionId;
        MenuEntry Item(string title, string key, string? branch = null) =>
            MenuFlyoutItem(title, WindowMenuAnchor.Action(window, () =>
            {
                if (session == SessionId) ChooseScope(key, branch);
            }));
        var items = new List<MenuEntry>
        {
            Item(L("diff.working_tree"), "working_tree"),
            Item(L("diff.branch_changes"), "branch"),
        };
        foreach (var value in ToolItems(gitDiff?["branches"]))
        {
            string branch = value.ToString();
            items.Add(Item(L("diff.base_branch").Replace("%{branch}", branch), "branch", branch));
        }
        foreach (var choice in ToolTurns().AsEnumerable().Reverse())
            items.Add(Item(ScopeLabel(choice), choice.Id));
        return [.. items];
    }

    private Node GitView(bool webCover = false)
    {
        var selection = new Signal<(TurnPatch? Turn, string? Root)>(default);
        Effect.Start(() =>
        {
            _ = Revision;
            _ = DiffVersion;
            var turns = ToolTurns();
            var selected = scopePick.Length == 0 ? turns.LastOrDefault() : turns.FirstOrDefault(t => t.Id == scopePick);
            selection.Value = (selected, (string?)SessionStatus?["cwd"] ?? (string?)SessionMeta?["cwd"]);
        });
        var scope = Row(Text(() => ScopeLabel(selection.Value.Turn)).FontSize(webCover ? 14 : 13).Color(Design.Ink), Design.Icon("chevron-down", 12))
            .AlignItems(Align.Center).Padding(webCover ? 12 : 10, 2).Height(32).Gap(8).CornerRadius(9).Border(1, Design.Border).Hover(s => s.Background(Design.Hover))
            .AccessibleName(L("diff.scope_menu")).TestId("diff-scope");
        var bar = Row(WindowMenuAnchor.Attach(scope, DiffScopes), Spacer().Grow(),
            Dynamic(() => Design.IconButton(SplitDiff ? "rows-2" : "columns-2",
                L(SplitDiff ? "diff.unified_view" : "diff.split_view"), () => SplitDiff = !SplitDiff, 15)),
            Design.IconButton("menu", L("diff.toggle_wrap"), () => WrapDiff = !WrapDiff, 15),
            Dynamic(() => Design.IconButton(IgnoreWhitespace ? "eye-off" : "eye", L("diff.toggle_whitespace"), () =>
            {
                IgnoreWhitespace = !IgnoreWhitespace;
                if (selection.Peek().Turn == null) RequestGitDiff();
            }, 15)),
            Design.IconButton("case-sensitive", L("diff.toggle_invisibles"), () => ShowInvisibles = !ShowInvisibles, 15))
            .AlignItems(Align.Center).Height(40).Padding(8, 0).Gap(1);
        return Column(bar, Dynamic(() =>
        {
            _ = DiffVersion;
            var (turn, root) = selection.Value;
            return DiffContent(turn, root);
        }).Grow()).AlignItems(Align.Stretch).Grow();
    }

    private Node DiffContent(TurnPatch? turn, string? root)
    {
        if (turn == null && !requestedDiff && !string.IsNullOrEmpty(root))
        {
            requestedDiff = true;
            var generation = diffRequest;
            window.Post(() =>
            {
                if (generation == diffRequest && requestedDiff) RequestGitDiff();
            });
        }

        JsonNode? files = turn?.Files ?? gitDiff?["changes"];
        var content = Column().AlignItems(Align.Stretch).Grow();
        if (turn == null && gitDiff is { } current && ToolString(current, "error") is { Length: > 0 } error)
            content.Add(Text(error).Color(Design.Muted).Wrap().Padding(12));
        if (turn == null && ToolBool(gitDiff, "truncated"))
            content.Add(Text(L("diff.truncated")).Color(Design.Muted).Wrap().Padding(12));
        if (turn?.Partial == true) content.Add(Text(L("diff.turn_partial")).Wrap().Color(Design.Warning).Padding(12, 4));
        var rows = MakeDiffRows(ToolItems(files), turn == null ? gitDiff?["texts"] : null,
            hideWhitespace: IgnoreWhitespace, readPreview: turn != null);
        if (rows.Count > 0)
        {
            var list = PatchList(rows, turn).Grow().TestId("diff-file-list");
            content.Add(list);
            content.Add(DiffSelectionBar(rows, turn));
            if (pendingDiffFile is { } target && rows.FindIndex(row =>
                    row.Type == "file" && (row.Key == target || row.FileName == target)) is >= 0 and var index)
                window.Post(() =>
                {
                    if (!list.IsMounted || pendingDiffFile != target) return;
                    list.ScrollToIndex(index, ScrollAlignment.Start);
                    pendingDiffFile = null;
                });
        }
        else content.Add(ToolEmpty("file", turn == null && gitDiff == null ? "diff.loading" : "diff.empty"));
        return content;
    }

    private sealed record PatchRow(string Key, string Type, JsonNode File, string FileName,
        UnifiedDiff.Line? Left = null, UnifiedDiff.Line? Right = null, int Added = 0, int Removed = 0,
        int Count = 0, bool Expandable = false, string? Issue = null, DiffDocument? Document = null);

    private List<PatchRow> MakeDiffRows(IEnumerable<JsonNode> files, JsonNode? texts, ISet<string>? collapsed = null,
        bool hideWhitespace = false, bool readPreview = false)
    {
        var result = new List<PatchRow>();
        int fileIndex = 0;
        foreach (var file in files)
        {
            string path = ToolString(file, "path");
            string cwd = ((string?)SessionMeta?["cwd"] ?? "").Replace('\\', '/').TrimEnd('/');
            string name = path.Replace('\\', '/');
            if (cwd.Length > 0 && name.StartsWith(cwd + "/", StringComparison.Ordinal)) name = name[(cwd.Length + 1)..];
            var fileText = texts is JsonArray array && fileIndex < array.Count ? array[fileIndex] : null;
            fileIndex++;
            bool folded = (collapsed ?? foldedFiles).Contains(path);
            var preview = readPreview && !folded ? LoadDiffContext(file) : null;
            string? before = (string?)fileText?["old"], after = (string?)fileText?["new"] ?? preview?.Text;
            var diff = new DiffDocument(path, FilePatch(file), before, after, hideWhitespace, expandedGaps);
            result.Add(new(path, "file", file, name, Added: diff.Added, Removed: diff.Removed, Document: diff));
            if (folded) continue;
            int ordinal = 0;
            string Key() => $"{path}\0{ordinal++}";
            void Line(UnifiedDiff.Line? left, UnifiedDiff.Line? right) =>
                result.Add(new(Key(), "line", file, name, left, right, Document: diff));
            if (diff.Parts.Count == 0)
            {
                result.Add(new(Key(), "no_text", file, name, Issue: L(diff.Binary ? "diff.binary" : "diff.no_text")));
                continue;
            }
            for (int i = 0; i < diff.Parts.Count;)
            {
                var (line, hidden) = diff.Parts[i];
                if (hidden != null)
                {
                    result.Add(new(hidden.Key, "gap", file, name, Count: hidden.Count, Expandable: hidden.Expandable,
                        Issue: diff.Mismatch ? L("diff.context_changed") : preview?.Error));
                    ++i;
                    continue;
                }
                if (line!.Marker == '@')
                {
                    result.Add(new(Key(), "hunk", file, name, line));
                    ++i;
                    continue;
                }
                if (line.Old != null && line.New != null)
                {
                    Line(line, line);
                    ++i;
                    continue;
                }
                int start = i;
                var removed = new List<UnifiedDiff.Line>();
                var added = new List<UnifiedDiff.Line>();
                while (i < diff.Parts.Count && diff.Parts[i].Code is { } item &&
                    item.Hunk == line.Hunk && item.Old.HasValue != item.New.HasValue)
                {
                    if (item.Old.HasValue) removed.Add(item);
                    else added.Add(item);
                    ++i;
                }
                for (int n = 0; n < Math.Min(removed.Count, added.Count); ++n)
                {
                    removed[n].Counterpart = added[n].Text;
                    added[n].Counterpart = removed[n].Text;
                }
                if (SplitDiff)
                {
                    for (int n = 0; n < Math.Max(removed.Count, added.Count); ++n)
                        Line(n < removed.Count ? removed[n] : null, n < added.Count ? added[n] : null);
                }
                else
                {
                    for (int n = start; n < i; ++n) Line(diff.Parts[n].Code, diff.Parts[n].Code);
                }
            }
        }
        return result;
    }

    private static string FilePatch(JsonNode file) => (string?)file["diff"]
        ?? (ToolString(file["patch"], "type") == "hunks" ? ToolString(file["patch"], "content") : "");

    private ListNode PatchList(List<PatchRow> rows, TurnPatch? turn, JsonNode? pullRequest = null,
        Func<PatchRow, Node?>? customRow = null)
    {
        bool wrap = WrapDiff;
        bool invisibles = ShowInvisibles;
        float width = 0;
        bool pending = false;
        ListNode? list = null;
        void Widen(float extent)
        {
            if (extent <= width) return;
            width = extent;
            if (pending) return;
            pending = true;
            window.Post(() =>
            {
                pending = false;
                if (list is { IsMounted: true }) list.ContentCrossExtent = width;
            });
        }
        list = List(() => rows, row => row.Key, row => customRow?.Invoke(row) ??
            PaintDiffRow(row, turn, pullRequest, wrap, invisibles, Widen)).Gap(0);
        if (!wrap) list.ContentCrossExtent = 0;
        return list;
    }

    private sealed class UnwrappedDiffCell : Node
    {
        private readonly Action<float> widen;
        private readonly bool split;

        internal UnwrappedDiffCell(Node cell, bool split, Action<float> widen)
        {
            this.widen = widen;
            this.split = split;
            AddChild(cell);
        }

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            var size = base.MeasureContent(pass, new Constraints(constraints.MinWidth, float.PositiveInfinity,
                constraints.MinHeight, constraints.MaxHeight), padding);
            if (size.Width > constraints.MaxWidth) widen(size.Width * (split ? 2 : 1));
            return constraints.Constrain(size);
        }
    }

    private Node PaintDiffRow(PatchRow row, TurnPatch? turn, JsonNode? pullRequest, bool wrap, bool invisibles,
        Action<float> widen)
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
            }).AccessibleName(row.FileName).ContextMenu(DiffFileMenu(row)).TestId("diff-file-" + row.FileName);
        }
        if (row.Type == "hunk") return Text(row.Left!.Text).Font(Design.Mono).FontSize(12).Color(Design.Muted).Padding(12, 2).Height(23);
        if (row.Type == "gap")
        {
            string count = L("diff.unmodified_lines").Replace("%{count}", row.Count.ToString());
            var band = Row().AlignItems(Align.Center).Padding(8, 0).Gap(4).MinHeight(Design.Compact ? 44 : 26)
                .Background(Design.Secondary);
            if (!row.Expandable)
            {
                band.Add(Text(count).FontSize(12).Color(Design.Muted));
                if (row.Issue != null) band.ToolTip(row.Issue);
                return band;
            }
            void Reveal(int direction)
            {
                expandedGaps[row.Key] = expandedGaps.GetValueOrDefault(row.Key).Extend(direction);
                DiffVersion++;
            }
            float target = Design.Compact ? 44 : 24;
            band.Add(Design.IconButton("chevron-up", L("diff.expand_gap_up"), () => Reveal(-1), 13, target));
            band.Add(Text(count).FontSize(12).Color(Design.Muted).Clickable(() => Reveal(0)).Focusable()
                .Role(Fuju.Accessibility.SemanticRole.Button).ToolTip(L("diff.expand_gap_all"))
                .AccessibleName(L("diff.expand_gap_all")));
            band.Add(Design.IconButton("chevron-down", L("diff.expand_gap_down"), () => Reveal(1), 13, target));
            return band;
        }
        if (row.Type == "no_text") return Text(row.Issue ?? L("diff.no_text")).FontSize(13).Color(Design.Muted).Padding(12, 3);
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
            void Number(int? number, bool baseSide)
            {
                Node gutter = Text(number?.ToString() ?? "").Font(Design.Mono).FontSize(11).Color(Design.Muted)
                    .TextAlign(TextAlignment.End).Width(44).Padding(0, 0, 8, 0);
                if (pullRequest == null && number is { } at) gutter = DiffGutter(gutter, row.Document!, turn, baseSide, at);
                cell.Add(gutter);
            }
            if (old != false) Number(line.Old, true);
            if (old != true) Number(line.New, false);
            var syntax = diffColors.GetValue(row.File, key => new FileColors(key));
            cell.Add(syntax.Line(row.FileName, line, old == true || line.New == null, wrap, invisibles, Unmounted));
            if (!ViewOnly && pullRequest != null)
            {
                bool baseLine = line.Old != null && (line.New == null || old == true);
                int? number = baseLine ? line.Old : line.New;
                cell.ContextMenu(MenuFlyoutItem(L("pull_requests.review.add_review_comment"), WindowMenuAnchor.Action(window,
                    () => _ = PrLineComment(pullRequest, row.File, FilePatch(row.File), baseLine, number))));
            }
            else if (pullRequest == null)
                cell.ContextMenu(DiffLineMenu(row.Document!, line, turn, old == true || line.New == null));
            return wrap ? cell : new UnwrappedDiffCell(cell, old.HasValue, widen).Grow();
        }
    }
}
