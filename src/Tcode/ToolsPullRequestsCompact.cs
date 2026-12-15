using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node CompactPullRequestRow(JsonNode link, JsonNode key, Action? dismissSheet)
    {
        var snapshot = link["snapshot"];
        string title = ToolString(snapshot, "title");
        string number = "#" + key["number"];
        var (glyph, tone) = ToolString(snapshot, "state") switch
        {
            "merged" => ("git-merge", Design.Merged),
            "closed" => ("git-pull-request-closed", Design.Danger),
            "open" when ToolBool(snapshot, "is_draft") => ("git-pull-request-draft", Design.Muted),
            "open" => ("git-pull-request", Design.Positive),
            _ => ("git-pull-request", Design.Muted)
        };
        var actions = PrLinkMenu(link, key);
        var heading = Row(Text(number).Font(Design.Mono).FontSize(14).LineHeight(20),
            Text(title).FontSize(16).LineHeight(24).MaxLines(1).MinWidth(0).Grow()).AlignItems(Align.Center).Gap(8);
        foreach (var badge in PrBadges(snapshot, false)) heading.Add(badge);
        string source = L("pull_requests.source_" + ToolString(link, "source"));
        string author = ToolString(snapshot?["author"], "login");
        string branch = snapshot == null ? "" : " · " + ToolString(snapshot, "head_branch") + " → " + ToolString(snapshot, "base_branch");
        var stats = Row().AlignItems(Align.Center);
        if (snapshot?["additions"] is { } plus && snapshot["deletions"] is { } minus)
            stats.Add(Row(Text(" · ").FontSize(14).Color(Design.Muted),
                Text("+" + plus).Font(Design.Mono).FontSize(14).Color(Design.Positive),
                Text(" −" + minus).Font(Design.Mono).FontSize(14).Color(Design.Negative)).AlignItems(Align.Center));
        Node Secondary(string text) => Text(text).FontSize(14).LineHeight(20).Color(Design.Muted).MaxLines(1);
        var details = new CompactPrMetadata(Secondary(source), Secondary(author.Length == 0 ? "" : " · " + author),
            Secondary(branch).Font(Design.Mono), stats);
        var menu = Design.IconButton("ellipsis", L("pull_requests.actions_for").Replace("%{number}", key["number"]?.ToString()), () => { }, 16, 44)
            .MenuFlyout(actions);
        return Row(Design.Icon(glyph, 16).Foreground(tone), Column(heading, details).AlignItems(Align.Stretch).Gap(2).MinWidth(0).Grow(), menu)
            .AlignItems(Align.Start).Gap(12).Padding(16, 8).MinHeight(56).Hover(s => s.Background(Design.Hover))
            .Clickable(() =>
            {
                if (dismissSheet != null)
                {
                    dismissSheet();
                    OpenTool("pull_requests");
                }
                _ = ReadPullRequest(key);
            }).AccessibleName(title).ContextMenu(actions);
    }

    private sealed class CompactPrMetadata : Layout
    {
        internal CompactPrMetadata(Node source, Node author, Node branches, Node totals)
        {
            AddChild(source);
            AddChild(author);
            AddChild(branches);
            AddChild(totals);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            const float height = 20;
            var unconstrained = new Constraints(0, float.PositiveInfinity, height, height);
            float source = children[0].Measure(unconstrained).Width;
            float author = children[1].Measure(unconstrained).Width;
            float branches = children[2].Measure(unconstrained).Width;
            float totals = children[3].Measure(unconstrained).Width;
            float width = float.IsFinite(constraints.MaxWidth) ? constraints.MaxWidth : source + author + branches + totals;
            totals = Math.Min(width, totals);
            source = Math.Min(source, width - totals);
            float available = width - source - totals;
            if (author + branches > available) author = 0;
            branches = Math.Min(branches, available - author);
            float x = 0;
            ReadOnlySpan<float> sizes = [source, author, branches, totals];
            for (int i = 0; i < sizes.Length; i++)
            {
                children[i].Measure(Constraints.Tight(new Size(sizes[i], height)));
                children[i].Place(x, 0);
                x += sizes[i];
            }
            return new Size(width, height);
        }
    }
}
