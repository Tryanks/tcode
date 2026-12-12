using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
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

    private static Node MarkdownChildren(ContainerBlock blocks, Workspace? open)
    {
        var column = Column().AlignItems(Align.Stretch);
        for (int i = 0; i < blocks.Count; i++)
        {
            var block = blocks[i];
            Node body = MarkdownBlock(block, open);
            if (i < blocks.Count - 1)
                body = Column(body).AlignItems(Align.Stretch).Padding(0, 0, 0, block is HeadingBlock ? 5 : 14);
            column.Add(body);
        }
        return column;
    }

    private static Node MarkdownBlock(Block block, Workspace? open)
    {
        switch (block)
        {
            case HeadingBlock heading:
                return InlineText(heading.Inline, open).FontSize(heading.Level switch { 1 => 18, 2 => 16, _ => 14 })
                    .FontWeight(heading.Level switch { 1 => 700, 6 => 500, _ => 600 });
            case MathBlock formula:
                return new Formula(formula.Lines.ToString(), true, open?.locale ?? new Locale());
            case FencedCodeBlock math when math.Info?.ToLowerInvariant() is "latex" or "tex" or "math":
                return new Formula(math.Lines.ToString(), true, open?.locale ?? new Locale());
#if !TCODE_BROWSER
            case FencedCodeBlock fence when string.Equals(fence.Info, "mermaid", StringComparison.OrdinalIgnoreCase):
                return new MermaidFence(fence.Lines.ToString(), open?.locale ?? new Locale(), open);
#endif
            case FencedCodeBlock fenced when fenced.Info is { Length: > 0 } language:
                return CodeFence(new HighlightedCode(fenced.Lines.ToString(), language), fenced.Lines.ToString(), open);
            case CodeBlock code:
                return CodeFence(Text(code.Lines.ToString()).Font(CodeFont).Selectable(), code.Lines.ToString(), open);
            case ParagraphBlock paragraph when open != null && paragraph.Inline?.FirstChild is LinkInline { IsImage: true, NextSibling: null } image
                && open.MarkdownImage(image, null) is { } blockImage:
                return blockImage;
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
                return MarkdownList(list, open);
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

    private static Node MarkdownList(ListBlock list, Workspace? open)
    {
        int depth = 0;
        for (Block? parent = list.Parent; parent != null; parent = parent.Parent)
            if (parent is ListBlock) depth++;
        int.TryParse(list.OrderedStart, out int start);
        string[] bullets = ["•", "◦", "▪", "‣", "⁃"];
        var items = Column().AlignItems(Align.Stretch);
        int index = 0;
        foreach (var item in list.OfType<ListItemBlock>())
        {
            string prefix = list.IsOrdered
                ? MarkdownOrdinal((long)start + index, start == 0 ? 0 : depth) + "."
                : bullets[Math.Min(depth, bullets.Length - 1)];
            var rows = Column().AlignItems(Align.Stretch).Gap(list.IsLoose ? 8 : 0);
            for (int i = 0; i < item.Count; i++)
            {
                var child = item[i];
                var body = MarkdownBlock(child, open);
                if (i == 0 && child is ParagraphBlock)
                    // Fuju hangs a trailing breakable space. The prefix occupies its full width.
                    rows.Add(Row(Text(prefix + "\u00A0").FontSize(16).LineHeight(26), body.Grow()).AlignItems(Align.Start));
                else
                    rows.Add(Column(body).AlignItems(Align.Stretch).Padding(child is ListBlock ? 16 : 20, 0, 0, 0));
            }
            items.Add(rows);
            index++;
        }
        return items;
    }

    private static string MarkdownOrdinal(long ordinal, int depth)
    {
        if (depth == 0) return ordinal.ToString(System.Globalization.CultureInfo.InvariantCulture);
        char first = depth == 1 ? 'A' : 'a';
        string result = "";
        while (ordinal > 0)
        {
            ordinal--;
            result = (char)(first + ordinal % 26) + result;
            ordinal /= 26;
        }
        return result;
    }

    private static Node CodeFence(Node code, string source, Workspace? owner)
    {
        var viewport = ScrollView(code.FontSize(13).LineHeight(26), ScrollAxes.Horizontal)
            .TestId("markdown-code-viewport");
        // GPUI paints the code surface one pixel below the surrounding paragraph boxes.
        var card = Stack(Column(viewport).AlignItems(Align.Stretch).Padding(14)).AlignItems(Align.Stretch)
            .Background(Design.MutedSurface).CornerRadius(12).Translate(0, 1);
        if (owner == null || source.Length == 0) return card;
        var corner = Stack(owner.CopyMessage(source, code: true)).Background(Design.MutedSurface).CornerRadius(8);
        card.Add(Column(corner).Padding(0, 4, 4, 0).AlignSelf(Align.End, Align.Start));
        return card.ContextMenu(MenuFlyoutItem(owner.L("markdown.code_copy"),
            () => { if (owner.window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(source); }));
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
                if (hyperlink.IsImage && open?.MarkdownImage(hyperlink, link) is { } image)
                {
                    spans.Add(InlineObject(image, hyperlink.Title ?? hyperlink.Url ?? ""));
                    continue;
                }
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

    private Node? MarkdownImage(LinkInline image, string? link)
    {
        if (image.Url is not { Length: > 0 } address) return null;
        string title = string.Concat(image.Descendants().OfType<LiteralInline>().Select(part => part.Content.ToString()));
        if (title.Length == 0) title = image.Title ?? L("markdown.open_image");
        Action? redirect = link == null ? null : () =>
        {
            if (Uri.TryCreate(link, UriKind.Absolute, out var uri) && WebLink(uri) is { } web) _ = UriLauncher.Open(web);
            else _ = OpenMessageLink(link);
        };
        if (Uri.TryCreate(address, UriKind.Absolute, out var uri) && !uri.IsFile)
        {
            if (uri.Scheme is "https" or "http") return RemoteMarkdownImage(uri, title, redirect);
            ImageSource source;
            if (uri.Scheme == "data" && address.IndexOf(',') is var comma && comma > 0 &&
                address.StartsWith("data:image/", StringComparison.OrdinalIgnoreCase) &&
                address[..comma].EndsWith(";base64", StringComparison.OrdinalIgnoreCase))
            {
                try { source = DecodeViewerImage(Convert.FromBase64String(address[(comma + 1)..])); }
                catch (FormatException) { return null; }
            }
            else return null;
            return Image(source).MaxWidth(Math.Max(1, window.Size.Width - 32)).MaxHeight(720).AccessibleName(title)
                .Focusable().Clickable(redirect ?? (() => OpenImage(title, source)));
        }
        string path = uri?.IsFile == true ? uri.LocalPath : Uri.UnescapeDataString(address);
        if (!path.StartsWith('/') && !path.StartsWith('\\') && !(path.Length > 2 && path[1] == ':'))
            path = Field(SessionMeta, "cwd").TrimEnd('/', '\\') + "/" + path;
        return new ImageThumbnail(this, title, OriginalFile(path), Math.Clamp(window.Size.Width - 32, 1, 720),
            720, null, fitted: true, redirect);
    }

    private Node RemoteMarkdownImage(Uri address, string title, Action? redirect)
    {
        var vector = SvgSource.FromUri(address);
        bool svg = address.AbsolutePath.EndsWith(".svg", StringComparison.OrdinalIgnoreCase);
        ImageSource chosen = svg ? vector : ImageSource.FromUri(address);
        ImageNode Thumbnail(ImageSource source) => Image(source).MaxWidth(Math.Max(1, window.Size.Width - 32)).MaxHeight(720);
        var thumbnail = Thumbnail(chosen);
        if (!svg)
            thumbnail.ErrorContent(error =>
            {
                if (error is not ImageDecodeException) return Text(title).Wrap();
                // Image services can return SVG from URLs without a filename or extension.
                chosen = vector;
                return Thumbnail(vector).ErrorContent(_ => Text(title).Wrap());
            });
        return thumbnail.AccessibleName(title).Focusable().Clickable(redirect ?? (() =>
            OpenImage(title, chosen, vectorFallback: chosen == vector ? null : vector)));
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
        if (IsImagePath(path))
        {
            OpenImage(Path.GetFileName(path.Replace('\\', '/')), null, OriginalFile(path));
            return;
        }
        string? body = null;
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
