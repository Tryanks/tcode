using Fuju;
using Fuju.Theming;
using Markdig;
using Markdig.Extensions.Tables;
using Markdig.Syntax;
using Markdig.Syntax.Inlines;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly MarkdownPipeline MarkdownParser = new MarkdownPipelineBuilder()
        .UsePipeTables().UseEmphasisExtras().UseAutoLinks().Build();

    internal static Node MessageMarkdown(string source) =>
        MarkdownChildren(Markdown.Parse(source, MarkdownParser));

    private static Node MarkdownChildren(ContainerBlock blocks) =>
        Column(blocks.Select(MarkdownBlock).ToArray()).Gap(6).AlignItems(Align.Stretch);

    private static Node MarkdownBlock(Block block)
    {
        switch (block)
        {
            case HeadingBlock heading:
                return InlineText(heading.Inline).FontSize(heading.Level switch { 1 => 22, 2 => 20, _ => 16 }).FontWeight(600);
            case CodeBlock code:
                return Text(code.Lines.ToString()).Font(CodeFont).Wrap().Selectable().Padding(8);
            case ParagraphBlock paragraph:
                return InlineText(paragraph.Inline);
            case Table table:
                var grid = Column().Gap(4);
                foreach (var row in table.OfType<TableRow>())
                {
                    var columns = Row().Gap(12).AlignItems(Align.Start);
                    foreach (var cell in row.OfType<TableCell>()) columns.Add(MarkdownChildren(cell).Grow());
                    grid.Add(columns.FontWeight(row.IsHeader ? 600 : 400));
                }
                return grid;
            case ListBlock list:
                var items = Column().Gap(3);
                int.TryParse(list.OrderedStart, out int number);
                foreach (var element in list.OfType<ListItemBlock>())
                    items.Add(Row(Text(list.IsOrdered ? (number++).ToString() + "." : "•"), MarkdownChildren(element).Grow()).Gap(8));
                return items;
            case QuoteBlock quote:
                return MarkdownChildren(quote).Padding(12, 2, 0, 2).Italic();
            case ThematicBreakBlock:
                return Separator();
            case ContainerBlock children:
                return MarkdownChildren(children);
            case LeafBlock leaf:
                return leaf.Inline is null ? Text(leaf.Lines.ToString()).Wrap().Selectable() : InlineText(leaf.Inline);
            default:
                return Column();
        }
    }

    private static TextNode InlineText(ContainerInline? inline)
    {
        var spans = new List<TextSpan>();
        if (inline != null) AddInlines(inline, spans, false, false, false, null);
        return Text(spans.ToArray()).Wrap().Selectable();
    }

    private static void AddInlines(ContainerInline children, List<TextSpan> spans, bool bold, bool italic, bool strike, Uri? link)
    {
        foreach (var inline in children)
        {
            if (inline is EmphasisInline emphasis)
            {
                AddInlines(emphasis, spans, bold || emphasis.DelimiterChar != '~' && emphasis.DelimiterCount >= 2,
                    italic || emphasis.DelimiterChar != '~' && emphasis.DelimiterCount % 2 == 1,
                    strike || emphasis.DelimiterChar == '~', link);
                continue;
            }
            if (inline is LinkInline hyperlink)
            {
                Uri.TryCreate(hyperlink.Url, UriKind.Absolute, out var url);
                AddInlines(hyperlink, spans, bold, italic, strike, WebLink(url));
                continue;
            }
            if (inline is ContainerInline nested)
            {
                AddInlines(nested, spans, bold, italic, strike, link);
                continue;
            }
            string text = inline switch
            {
                LiteralInline literal => literal.Content.ToString(), CodeInline code => code.Content,
                LineBreakInline => "\n", AutolinkInline auto => auto.Url,
                HtmlEntityInline entity => entity.Transcoded.ToString(), HtmlInline html => html.Tag,
                _ => inline.ToString() ?? ""
            };
            Uri? target = link;
            if (inline is AutolinkInline autolink && Uri.TryCreate(autolink.Url, UriKind.Absolute, out var autoUrl))
                target = WebLink(autoUrl);
            var span = target is null ? Span(text) : Hyperlink(text, () => { _ = UriLauncher.Open(target); });
            if (bold) span.Bold();
            if (italic) span.Italic();
            if (strike) span.Strikethrough();
            if (inline is CodeInline) span.Font(CodeFont);
            spans.Add(span);
        }
    }

    private static Uri? WebLink(Uri? uri) => uri?.Scheme is "https" or "http" or "mailto" ? uri : null;
}
