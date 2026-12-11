using Fuju;
using Fuju.Fluent;
using System.Text;
using System.Text.RegularExpressions;
using Fuju.Theming;
using Markdig;
using Markdig.Extensions.Tables;
using Markdig.Extensions.Mathematics;
using Markdig.Syntax;
using Markdig.Syntax.Inlines;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly MarkdownPipeline MarkdownParser = ConversationParser();

    private Node LinkedMarkdown(string source) => MessageMarkdown(source, this);

    internal static Node MessageMarkdown(string source, Workspace? open = null) =>
        MarkdownChildren(Markdown.Parse(source, MarkdownParser), open);

    private static Node MarkdownChildren(ContainerBlock blocks, Workspace? open) =>
        Column(blocks.Select(block => MarkdownBlock(block, open)).ToArray()).Gap(12).AlignItems(Align.Stretch);

    private static Node MarkdownBlock(Block block, Workspace? open)
    {
        switch (block)
        {
            case HeadingBlock heading:
                return InlineText(heading.Inline, open).FontSize(heading.Level switch { 1 => 24, 2 => 20, _ => 16 }).FontWeight(600);
            case MathBlock formula:
                return new Formula(formula.Lines.ToString(), true, open?.locale ?? new Locale());
            case FencedCodeBlock math when math.Info?.ToLowerInvariant() is "latex" or "tex" or "math":
                return new Formula(math.Lines.ToString(), true, open?.locale ?? new Locale());
#if !TCODE_BROWSER
            case FencedCodeBlock fence when string.Equals(fence.Info, "mermaid", StringComparison.OrdinalIgnoreCase):
                return new MermaidFence(fence.Lines.ToString(), open?.locale ?? new Locale());
#endif
            case FencedCodeBlock fenced when fenced.Info is { Length: > 0 } language:
                return CodeFence(new HighlightedCode(fenced.Lines.ToString(), language), fenced.Lines.ToString(), language, open);
            case CodeBlock code:
                return CodeFence(Text(code.Lines.ToString()).Font(CodeFont).Wrap().Selectable(), code.Lines.ToString(), "", open);
            case ParagraphBlock paragraph:
                return InlineText(paragraph.Inline, open);
            case Table table:
                var grid = Column().Gap(4);
                foreach (var row in table.OfType<TableRow>())
                {
                    var columns = Row().Gap(12).AlignItems(Align.Start);
                    foreach (var cell in row.OfType<TableCell>()) columns.Add(MarkdownChildren(cell, open).Grow());
                    grid.Add(columns.FontWeight(row.IsHeader ? 600 : 400));
                }
                return grid;
            case ListBlock list:
                var items = Column().Gap(0);
                int.TryParse(list.OrderedStart, out int number);
                foreach (var element in list.OfType<ListItemBlock>())
                    items.Add(Row(Text(list.IsOrdered ? (number++).ToString() + "." : "•"), MarkdownChildren(element, open).Grow()).Gap(8));
                return items;
            case QuoteBlock quote:
                return MarkdownChildren(quote, open).Padding(12, 2, 0, 2).Italic();
            case ThematicBreakBlock:
                return Separator();
            case ContainerBlock children:
                return MarkdownChildren(children, open);
            case LeafBlock leaf:
                return leaf.Inline is null ? Text(leaf.Lines.ToString()).Wrap().Selectable() : InlineText(leaf.Inline, open);
            default:
                return Column();
        }
    }

    private static Node CodeFence(Node code, string source, string syntax, Workspace? owner)
    {
        var header = Row(Text(syntax).FontSize(12).Color(Design.Muted).Grow()).AlignItems(Align.Center);
        if (owner != null && source.Length > 0) header.Add(owner.CopyMessage(source));
        return Column(header, code.FontSize(13).LineHeight(20)).Gap(4).Padding(12).Background(Design.Secondary)
            .CornerRadius(10).AlignItems(Align.Stretch);
    }

    private static TextNode InlineText(ContainerInline? inline, Workspace? open)
    {
        var spans = new List<TextSpan>();
        if (inline != null) AddInlines(inline, spans, false, false, false, null, open);
        return Text(spans.ToArray()).FontSize(16).LineHeight(26).Color(Design.Ink).Wrap().Selectable();
    }

    private static void AddInlines(ContainerInline children, List<TextSpan> spans, bool bold, bool italic, bool strike, string? link, Workspace? open)
    {
        foreach (var inline in children)
        {
            if (inline is MathInline math)
            {
                spans.Add(InlineFormula(math.Content.ToString(), math.DelimiterCount > 1, open));
                continue;
            }
            if (inline is MathNotation latex)
            {
                spans.Add(InlineFormula(latex.Source, latex.Display, open));
                continue;
            }
            if (inline is EmphasisInline emphasis)
            {
                AddInlines(emphasis, spans, bold || emphasis.DelimiterChar != '~' && emphasis.DelimiterCount >= 2,
                    italic || emphasis.DelimiterChar != '~' && emphasis.DelimiterCount % 2 == 1,
                    strike || emphasis.DelimiterChar == '~', link, open);
                continue;
            }
            if (inline is LinkInline hyperlink)
            {
                AddInlines(hyperlink, spans, bold, italic, strike, hyperlink.Url, open);
                continue;
            }
            if (inline is ContainerInline nested)
            {
                AddInlines(nested, spans, bold, italic, strike, link, open);
                continue;
            }
            string text = inline switch
            {
                LiteralInline literal => literal.Content.ToString(), CodeInline code => code.Content,
                LineBreakInline => "\n", AutolinkInline auto => auto.Url,
                HtmlEntityInline entity => entity.Transcoded.ToString(), HtmlInline html => html.Tag,
                _ => inline.ToString() ?? ""
            };
            string? target = inline is AutolinkInline autolink ? autolink.Url : link;
            TextSpan span = Span(text);
            if (!string.IsNullOrWhiteSpace(target))
            {
                if (Uri.TryCreate(target, UriKind.Absolute, out var url) && WebLink(url) is { } web)
                    span = Hyperlink(text, () => { _ = UriLauncher.Open(web); });
                else if (open != null) span = Hyperlink(text, () => { _ = open.OpenMessageLink(target); });
            }
            if (bold) span.Bold();
            if (italic) span.Italic();
            if (strike) span.Strikethrough();
            if (inline is CodeInline) span.Font(CodeFont).Background(Design.Secondary);
            spans.Add(span);
        }
    }

    private async Task OpenMessageLink(string address)
    {
        if (address.StartsWith("tcode-thread://", StringComparison.OrdinalIgnoreCase))
        {
            var target = address["tcode-thread://".Length..].Split('#', 2);
            var parts = target[0].Split('@', 2);
            long? position = target.Length > 1 && long.TryParse(target[1], out var record) && record >= 0 ? record : null;
            if (parts.Length > 1 && parts[1] != HostId && parts[1] != (string?)Hosting?["host_id"])
            {
                if (OperatingSystem.IsBrowser())
                {
                    Error = L("chat.remote_thread_native");
                    return;
                }
                var owner = paneOwner ?? this;
                if (owner.ActivateRemoteThread is { } activate) activate(parts[1], parts[0], position);
                else owner.OpenMachineChooser();
                return;
            }
            if (!Common.Sessions.ContainsKey(parts[0])) return;
            OpenAtEntry(parts[0], position is { } at ? "#" + at : null);
            return;
        }
        var cwd = Field(SessionMeta, "cwd");
        string path;
        if (address.StartsWith("file://", StringComparison.OrdinalIgnoreCase) && Uri.TryCreate(address, UriKind.Absolute, out var uri))
            path = Uri.UnescapeDataString(uri.AbsolutePath);
        else
        {
            if (address.Contains("://") || address.StartsWith("data:", StringComparison.OrdinalIgnoreCase) ||
                address.StartsWith("javascript:", StringComparison.OrdinalIgnoreCase)) return;
            path = Uri.UnescapeDataString(Regex.Replace(address, @"(?:#L[0-9]+(?:-L?[0-9]+)?|:[0-9]+(?::[0-9]+)?)$", ""));
        }
        bool absolute = path.StartsWith('/') || path.StartsWith('\\') || path.Length > 2 && path[1] == ':';
        if (!absolute) path = cwd.TrimEnd('/', '\\') + "/" + path;
        string host = HostId, session = SessionId;
        string? body = null;
        if (!IsImagePath(path))
        {
            var response = await Query("read_file_preview", new() { ["path"] = path }).ConfigureAwait(false);
            if (Field(response, "type") == "file_bytes")
            {
                var bytes = Convert.FromBase64String(Field(response, "content"));
                try { body = new UTF8Encoding(false, true).GetString(bytes); }
                catch (DecoderFallbackException) { }
            }
        }
        window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested || host != HostId || session != SessionId) return;
            _ = Dialog.Show(this, new ContentDialog { Title = Path.GetFileName(path.Replace('\\', '/')),
                Content = () =>
                {
                    Node preview = AttachmentPreview(path);
                    if (body != null) preview = Column(Text(body).Font(CodeFont).Wrap().Selectable(), preview).Gap(6);
                    return ScrollView(preview).MaxHeight(400);
                }, CloseButtonText = L("hosts.close") });
        });
    }

    private static Uri? WebLink(Uri? uri) => uri?.Scheme is "https" or "http" or "mailto" ? uri : null;
}
