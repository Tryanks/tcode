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
    private enum DiffSource { Latest, WorkingTree, Branch, Turn, Edit, Approval }

    private readonly record struct PatchScope(DiffSource Source, string Id = "", string Session = "")
    {
        public static PatchScope Entry(ConversationEntry entry) =>
            new(entry.Kind == "file_change" ? DiffSource.Edit : DiffSource.Turn, entry.Key);
    }

    private PatchScope scopePick;
    private bool requestedDiff;

    private void ResetDiffSurface()
    {
        scopePick = default;
        requestedDiff = false;
        foldedFiles.Clear();
        expandedGaps.Clear();
        diffMark.Value = null;
        pendingDiffFile = null;
    }

    private string? pendingDiffFile;
    private sealed record TurnPatch(PatchScope Scope, long Number, JsonArray Files, bool Partial, long? Ended = null);

    private List<TurnPatch> ToolTurns(bool includeEdits = false)
    {
        var turns = new List<TurnPatch>();
        foreach (var entry in Transcript())
        {
            if (entry.Kind != "turn_changes_updated" && !(includeEdits && entry.Kind == "file_change")) continue;
            if (entry.Data["changes"] is not JsonArray { Count: > 0 } files) continue;
            long number = conversationLog.AbsoluteTurn(entry) + 1;
            turns.Add(new(PatchScope.Entry(entry), number, files, ToolString(entry.Data, "completeness") == "partial", entry.FinishedAt));
        }
        return turns;
    }

    private IEnumerable<TurnPatch> ProposedEdits()
    {
        static IEnumerable<TurnPatch> Patches(string session, JsonNode? requests)
        {
            foreach (var request in Elements(requests))
                if (request["kind"]?["changes"] is JsonArray { Count: > 0 } files)
                    yield return new(new(DiffSource.Approval, Field(request, "id"), session), 0, files, false);
        }
        foreach (var patch in Patches(SessionId, SessionStatus?["pending_approvals"])) yield return patch;
        foreach (var child in Elements(SessionStatus?["child_requests"]))
            foreach (var patch in Patches(Field(child, "child_id"), child["approvals"])) yield return patch;
    }

    private void OpenChange(PatchScope turn, string? path = null)
    {
        if (!IsToolOpen("diff")) OpenTool("diff");
        ChooseScope(turn);
        if (path == null) return;
        pendingDiffFile = path;
        foldedFiles.Remove(path);
        DiffVersion++;
    }

    private string ScopeLabel(TurnPatch? turn)
    {
        if (turn == null)
            return L(scopePick.Source switch
            {
                DiffSource.Branch => "diff.branch_changes",
                DiffSource.Approval or DiffSource.Edit or DiffSource.Turn => "diff.scope_menu",
                _ => "diff.working_tree"
            });
        if (turn.Scope.Source == DiffSource.Turn)
            return L("diff.turn").Replace("%{count}", turn.Number.ToString());
        string name = Path.GetFileName(ToolString(turn.Files[0], "path").Replace('\\', '/'));
        return L(turn.Scope.Source == DiffSource.Approval ? "diff.proposed" : "diff.edit").Replace("%{name}", name);
    }

    private void ChooseScope(PatchScope key, string? branch = null)
    {
        scopePick = key;
        if (branch != null) DiffBase = branch;
        foldedFiles.Clear();
        expandedGaps.Clear();
        diffMark.Value = null;
        pendingDiffFile = null;
        DiscardDiff();
        requestedDiff = key.Source is DiffSource.Branch or DiffSource.WorkingTree;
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
        MenuEntry Item(string title, PatchScope key, string? branch = null) =>
            MenuFlyoutItem(title, WindowMenuAnchor.Action(window, () =>
            {
                if (session == SessionId) ChooseScope(key, branch);
            }));
        var items = new List<MenuEntry>
        {
            Item(L("diff.working_tree"), new(DiffSource.WorkingTree)),
            Item(L("diff.branch_changes"), new(DiffSource.Branch)),
        };
        foreach (var value in ToolItems(gitDiff?["branches"]))
        {
            string branch = value.ToString();
            items.Add(Item(L("diff.base_branch").Replace("%{branch}", branch), new(DiffSource.Branch), branch));
        }
        foreach (var choice in ProposedEdits().Concat(ToolTurns().AsEnumerable().Reverse()))
            items.Add(Item(ScopeLabel(choice), choice.Scope));
        return [.. items];
    }

    private Node GitView(bool webCover = false)
    {
        var selection = new Signal<(TurnPatch? Turn, string? Root)>(default);
        Effect.Start(() =>
        {
            _ = Revision;
            _ = DiffVersion;
            var selected = scopePick.Source switch
            {
                DiffSource.Latest => ToolTurns().LastOrDefault(),
                DiffSource.Approval => ProposedEdits().FirstOrDefault(t => t.Scope == scopePick),
                DiffSource.Turn or DiffSource.Edit => ToolTurns(includeEdits: true).FirstOrDefault(t => t.Scope == scopePick),
                _ => null
            };
            selection.Value = (selected, (string?)SessionStatus?["cwd"] ?? (string?)SessionMeta?["cwd"]);
        });
        var scope = Row(Text(() => { _ = DiffVersion; return ScopeLabel(selection.Value.Turn); })
                .FontSize(webCover ? 14 : 13).Color(Design.Ink).MaxLines(1).MinWidth(0), Design.Icon("chevron-down", 12))
            .AlignItems(Align.Center).Padding(webCover ? 12 : 10, 2).Height(32).Gap(8).CornerRadius(9).Border(1, Design.Border).Hover(s => s.Background(Design.Hover))
            .MinWidth(0).AccessibleName(L("diff.scope_menu")).TestId("diff-scope");
        var bar = Row(WindowMenuAnchor.Attach(scope, DiffScopes), Spacer().Grow(),
            Dynamic(() => Design.IconButton(SplitDiff ? "rows-2" : "columns-2",
                L(SplitDiff ? "diff.unified_view" : "diff.split_view"), () => SplitDiff = !SplitDiff, 15)),
            Design.IconButton("menu", L("diff.toggle_wrap"), () => WrapDiff = !WrapDiff, 15),
            Dynamic(() => Design.IconButton(IgnoreWhitespace ? "eye-off" : "eye", L("diff.toggle_whitespace"), () =>
            {
                IgnoreWhitespace = !IgnoreWhitespace;
                if (selection.Peek().Turn == null && requestedDiff) RequestGitDiff();
            }, 15)),
            Design.IconButton("case-sensitive", L("diff.toggle_invisibles"), () => ShowInvisibles = !ShowInvisibles, 15))
            .AlignItems(Align.Center).Height(40).Padding(8, 0).Gap(1);
        return Column(bar, Dynamic(() =>
        {
            var (turn, root) = selection.Value;
            if (turn == null) _ = DiffVersion;
            return DiffContent(turn, root);
        }).Grow()).AlignItems(Align.Stretch).Grow();
    }

    private Node DiffContent(TurnPatch? turn, string? root)
    {
        if (turn == null && scopePick.Source is DiffSource.Approval or DiffSource.Edit or DiffSource.Turn)
            return ToolEmpty("file", "diff.unavailable");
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
        if (ToolItems(files).Any())
        {
            _ = SplitDiff;
            var rows = new Signal<List<PatchRow>>([]);
            var list = PatchList(() => rows.Value, turn).Grow().TestId("diff-file-list");
            content.Add(list);
            content.Add(Dynamic(() => DiffSelectionBar(rows.Value, turn)));
            Effect.Start(() =>
            {
                _ = DiffVersion;
                var patch = MakeDiffRows(ToolItems(files), turn == null ? gitDiff?["texts"] : null,
                    hideWhitespace: IgnoreWhitespace, readPreview: turn is { Scope.Source: not DiffSource.Approval });
                rows.Value = patch;
                if (pendingDiffFile is { } target && patch.FindIndex(row =>
                        row.Type == "file" && (row.Key == target || row.FileName == target)) is >= 0 and var index)
                    window.Post(() =>
                    {
                        if (!list.IsMounted || pendingDiffFile != target) return;
                        list.ScrollToIndex(index, ScrollAlignment.Start);
                        pendingDiffFile = null;
                    });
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

    private ListNode PatchList(Func<List<PatchRow>> rows, TurnPatch? turn, JsonNode? pullRequest = null,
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
        list = List(rows, row => row.Key, row => customRow?.Invoke(row) ??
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
