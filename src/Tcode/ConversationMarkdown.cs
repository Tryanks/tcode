using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
using System.Text;
using System.Text.RegularExpressions;
using Fuju.Animation;
using Md = Fuju.Markdown;
using Markdig;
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
        MessageMarkdown(() => source, static () => false, open);

    internal static Md.MarkdownView MessageMarkdown(Func<string> source, Func<bool> streaming, Workspace? open = null)
    {
        var language = open?.locale ?? new Locale();
        var diagrams = new Dictionary<int, MermaidPreview>();
        var view = Md.MarkdownUI.Markdown(source, streaming)
            .Pacing(Md.MarkdownPacing.Smooth(320, TimeSpan.FromMilliseconds(240)))
            .Reveal(TextEffects.Fade(Motion.Milliseconds(140), TimeSpan.FromMilliseconds(8), TextEffectUnit.Word))
            .CopyLabel(language.Get("markdown.code_copy"))
            .Render<Md.Paragraph>(paragraph => SpecialParagraph(source(), paragraph, language, open))
            .Render<Md.CodeBlock>(block =>
            {
                if (block.Language.Length == 0) return null;
                var text = block.Code.EndsWith('\n') ? block.Code[..^1] : block.Code;
                switch (block.Language.ToLowerInvariant())
                {
                    case "latex": case "tex": case "math":
                        return new Formula(text, true, language);
                    case "mermaid":
                        if (!diagrams.TryGetValue(block.SourceStart, out var preview))
                            diagrams.Add(block.SourceStart, preview = new());
                        return new MermaidFence(text, language, open, preview, () => !block.IsClosed && streaming());
                    default:
                        return CodeFence(new HighlightedCode(text, block.Language), text, open);
                }
            });
        if (open != null)
            view.Images((address, title) => open.MarkdownImage(address, title, null))
                .OnLinkClick(open.OpenDestination);
        return view;
    }

    private static Node? SpecialParagraph(string source, Md.Paragraph paragraph, Locale language, Workspace? open)
    {
        int start = Math.Clamp(paragraph.SourceStart, 0, source.Length);
        int end = Math.Clamp(paragraph.SourceEnd, start, source.Length);
        var section = source.AsSpan(start, end - start);
        if (!section.Contains('$') && !section.Contains(@"\(", StringComparison.Ordinal) && !section.Contains(@"\[", StringComparison.Ordinal) &&
            !section.Contains("[![", StringComparison.Ordinal)) return null;
        var blocks = Markdown.Parse(section.ToString(), MarkdownParser);
        if (blocks.Count != 1) return null;
        if (blocks[0] is MathBlock formula) return new Formula(formula.Lines.ToString(), true, language);
        if (blocks[0] is not ParagraphBlock { Inline: { } inline }) return null;
        if (!inline.Descendants().Any(child => child is MathInline or MathNotation or LinkInline { IsImage: true }))
            return null;
        return InlineText(inline, open);
    }

    private static Node CodeFence(Node code, string source, Workspace? owner)
    {
        var viewport = ScrollView(code.FontSize(13).LineHeight(26), ScrollAxes.Horizontal)
            .TestId("markdown-code-viewport");
        var card = Stack(Column(viewport).AlignItems(Align.Stretch).Padding(14)).AlignItems(Align.Stretch)
            .Background(Design.MutedSurface).CornerRadius(12);
        if (source.Length == 0) return card;
        var window = AppWindow.Current;
        string copy = owner?.L("markdown.code_copy") ?? new Locale().Get("markdown.code_copy");
        void Copy() { if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(source); }
        var corner = Stack(owner?.CopyMessage(source, code: true) ?? Design.IconButton("copy", copy, Copy, 14, 24))
            .Background(Design.MutedSurface).CornerRadius(8);
        card.Add(Column(corner).Padding(0, 4, 4, 0).AlignSelf(Align.End, Align.Start));
        return card.ContextMenu(MenuFlyoutItem(copy, Copy));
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
        return MarkdownImage(address, title, link);
    }

    private void OpenDestination(string address)
    {
        if (Uri.TryCreate(address, UriKind.Absolute, out var uri) && WebLink(uri) is { } web) _ = UriLauncher.Open(web);
        else _ = OpenMessageLink(address);
    }

    private Node? MarkdownImage(string address, string title, string? link)
    {
        if (string.IsNullOrWhiteSpace(address)) return null;
        if (title.Length == 0) title = L("markdown.open_image");
        Action? redirect = link == null ? null : () => OpenDestination(link);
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
