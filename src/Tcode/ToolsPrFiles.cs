using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly HashSet<string> collapsedPrFiles = new(StringComparer.Ordinal);
    private bool prFilesLoaded;
    [State] private partial bool PrIgnoreWhitespace { get; set; }
    [State] private partial bool PrFileColumn { get; set; } = true;
    [State] private partial string PrFileFilter { get; set; } = "";

    private void ResetPrFileList()
    {
        collapsedPrFiles.Clear();
        PrFileFilter = "";
        PrFileColumn = true;
    }

    private Node PrFileList(JsonNode key)
    {
        bool compact = Design.Compact;
        var rows = MakeDiffRows(prFiles, null, collapsedPrFiles, PrIgnoreWhitespace);
        var starts = rows.Select((row, index) => (row, index)).Where(r => r.row.Type == "file")
            .ToDictionary(r => r.row.FileName, r => r.index, StringComparer.Ordinal);
        ListNode? patch = null;
        void Jump(string path)
        {
            if (starts.TryGetValue(path, out int index)) patch?.ScrollToIndex(index);
            PullRequestFile = path;
        }
        void Fold(string path)
        {
            if (!collapsedPrFiles.Add(path)) collapsedPrFiles.Remove(path);
            PullRequestVersion++;
        }
        Node Entry(JsonNode file, bool inList)
        {
            string path = ToolString(file, "path");
            var entry = Row().AlignItems(Align.Center).Gap(6).Height(compact ? 44 : 34).Padding(8, 0);
            if (!inList) entry.Add(Design.Icon(collapsedPrFiles.Contains(path) ? "chevron-right" : "chevron-down", 12));
            entry.Add(Design.Icon("file", 14).Foreground(Design.Muted));
            entry.Add(Text(path).FontSize(inList ? 12 : 14).MaxLines(1).MinWidth(0).Grow());
            if (file["additions"] != null) entry.Add(Text("+" + file["additions"]).FontSize(12).Color(Design.Positive));
            if (file["deletions"] != null) entry.Add(Text("−" + file["deletions"]).FontSize(12).Color(Design.Negative));
            entry.Add(CheckBox(inList ? "" : L("pull_requests.files.viewed"), () => prViewed.Contains(path),
                    selected => _ = SetPrViewed(key, path, selected)).Enabled(() => !ViewOnly)
                .AccessibleName(L(prViewed.Contains(path) ? "pull_requests.files.mark_unviewed" : "pull_requests.files.mark_viewed")));
            if (!inList) entry.Background(Design.Secondary);
            else entry.Background(() => (PullRequestFile.Length == 0 ? path == ToolString(prFiles.FirstOrDefault(), "path")
                : PullRequestFile == path) ? window.Theme.Get(Design.Active) : Color.Transparent);
            return entry.CornerRadius(8).Clickable(() => { if (inList) Jump(path); else Fold(path); }).AccessibleName(path);
        }

        patch = PatchList(() => rows, null, key, row =>
        {
            if (row.Type == "file") return Entry(row.File, false);
            if (row.Type == "no_text" && ToolString(row.File["patch"], "type") is "binary" or "oversized")
                return Text(L(ToolString(row.File["patch"], "type") == "binary" ? "diff.binary" : "diff.truncated")).Color(Design.Muted);
            return null;
        }).TestId("pr-patch");
        int count = prFiles.Count;
        string label = L(prFilesCursor != null ? "pull_requests.files.count_more" : count == 1 ? "pull_requests.files.count_one"
            : "pull_requests.files.count").Replace("%{count}", count.ToString());
        var bar = Row().AlignItems(Align.Center).Padding(8, 0).Gap(4).Height(compact ? 44 : 40);
        var jump = prFiles.Select(f => { string path = ToolString(f, "path"); return MenuFlyoutItem(path, () => Jump(path)); }).ToArray();
        var chooser = Row(Text(label).FontSize(13), Design.Icon("chevron-down", 12)).Gap(4).MenuFlyout(jump).AccessibleName(label);
        bar.Add(chooser);
        bar.Add(Text(L("pull_requests.files.viewed_count").Replace("%{viewed}", prViewed.Count.ToString())
            .Replace("%{total}", count.ToString())).FontSize(compact ? 14 : 12).Color(Design.Muted));
        if (!ViewOnly && prActionState != null && ToolItems(prConversation?["permissions"]?["verdicts"]).Any())
        {
            var draft = ReviewDraft(key);
            var text = L(draft == null ? "pull_requests.review.entry" : "pull_requests.review.finish");
            var review = Row(Design.Icon("message-square", 14), Text(text).FontSize(14)).Height(compact ? 44 : 28)
                .Padding(8, 0).AlignItems(Align.Center).Gap(4).CornerRadius(8).Hover(s => s.Background(Design.Hover));
            bar.Add(review.Clickable(() => _ = OpenPrReview(key, review.BoundsInWindow)).AccessibleName(text));
            if (draft != null)
                bar.Add(Button(L("pull_requests.review.discard"), async () =>
                {
                    var count = ToolItems(draft["comments"]).Count();
                    if (await Form(L("pull_requests.review.discard_title"), Text(PrLabel(key, "pull_requests.review.discard_desc")
                        .Replace("%{count}", count.ToString())).Wrap(), "pull_requests.review.discard_confirm") &&
                        JsonNode.DeepEquals(key, selectedPrKey) && !ViewOnly)
                        await PrDraftEdit(key, "discard");
                }));
        }
        bar.Add(Spacer().Grow());
        bar.Add(Design.IconButton(SplitDiff ? "rows-2" : "columns-2", L(SplitDiff ? "diff.unified_view" : "diff.split_view"), () => SplitDiff = !SplitDiff, 14));
        bar.Add(Design.IconButton("menu", L("diff.toggle_wrap"), () => WrapDiff = !WrapDiff, 14));
        bar.Add(Design.IconButton(PrIgnoreWhitespace ? "eye-off" : "eye", L("diff.toggle_whitespace"),
            () => PrIgnoreWhitespace = !PrIgnoreWhitespace, 14));
        bar.Add(Design.IconButton("case-sensitive", L("diff.toggle_invisibles"), () => ShowInvisibles = !ShowInvisibles, 14));
        bool folded = collapsedPrFiles.Count >= count;
        bar.Add(Design.IconButton(folded ? "chevrons-up-down" : "chevrons-down-up",
            L(folded ? "pull_requests.files.expand_all" : "pull_requests.files.collapse_all"), () =>
            {
                collapsedPrFiles.Clear();
                if (!folded) foreach (var f in prFiles) collapsedPrFiles.Add(ToolString(f, "path"));
                PullRequestVersion++;
            }, 14));
        Node? toggle = null;
        if (!compact)
        {
            toggle = Design.IconButton("panel-left", L(PrFileColumn ? "pull_requests.files.hide_list" : "pull_requests.files.show_list"),
                () => PrFileColumn = !PrFileColumn, 14);
            bar.Add(toggle);
        }

        Node? navigation = null;
        if (!compact && PrFileColumn)
        {
            var search = TextField(() => PrFileFilter, value => PrFileFilter = value).Placeholder(L("pull_requests.files.filter"))
                .AccessibleName(L("pull_requests.files.filter")).Height(32);
            var paths = List(() => prFiles.Where(f => ToolString(f, "path").Contains(PrFileFilter, StringComparison.OrdinalIgnoreCase)).ToArray(),
                f => ToolString(f, "path"), f => Entry(f, true));
            navigation = Row(Column(Text(label).FontSize(12).Color(Design.Muted).Padding(8, 4), search, paths.Grow())
                .Padding(4, 0).Gap(4).AlignItems(Align.Stretch).Width(279), Spacer().Width(1).Background(Design.Border))
                .AlignItems(Align.Stretch).Width(280);
        }
        return new ReviewFilesLayout(bar, patch, navigation, chooser, toggle, compact ? 44 : 40).MinHeight(0).Grow();
    }

    internal sealed class ReviewFilesLayout : Node
    {
        private readonly Node chooser;
        private readonly Node? navigation, toggle;

        internal ReviewFilesLayout(Node bar, Node patch, Node? navigation, Node chooser, Node? toggle, int height)
        {
            this.chooser = chooser;
            this.navigation = navigation;
            this.toggle = toggle;
            var content = Row().AlignItems(Align.Stretch).Grow().MinHeight(0);
            if (navigation != null) content.Add(navigation);
            content.Add(patch.Grow().MinWidth(0));
            AddChild(Column(ScrollView(bar, ScrollAxes.Horizontal).Height(height), content)
                .AlignItems(Align.Stretch).MinHeight(0).Grow());
        }

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            bool wide = constraints.MaxWidth >= 720;
            if (toggle != null) toggle.IsVisible = wide;
            if (navigation != null) navigation.IsVisible = wide;
            chooser.IsVisible = !wide || navigation == null;
            return base.MeasureContent(pass, constraints, padding);
        }
    }
}
