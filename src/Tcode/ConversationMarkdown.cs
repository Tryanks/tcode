using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
using System.Text;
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
        view.OnPointerReleased(e =>
        {
            if (view.Children is [var region]) KeepSelectionFocus(e, region);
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
        bool links = open != null && (section.Contains("](", StringComparison.Ordinal) ||
            section.Contains("://", StringComparison.Ordinal) || section.Contains("www.", StringComparison.Ordinal));
        if (!links && !section.Contains('$') && !section.Contains(@"\(", StringComparison.Ordinal) && !section.Contains(@"\[", StringComparison.Ordinal) &&
            !section.Contains("[![", StringComparison.Ordinal)) return null;
        var blocks = Markdown.Parse(section.ToString(), MarkdownParser);
        if (blocks.Count != 1) return null;
        if (blocks[0] is MathBlock formula) return new Formula(formula.Lines.ToString(), true, language);
        if (blocks[0] is not ParagraphBlock { Inline: { } inline }) return null;
        if (!inline.Descendants().Any(child => child is MathInline or MathNotation or LinkInline { IsImage: true } ||
                links && child is LinkInline or AutolinkInline)) return null;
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
        var links = new Dictionary<TextSpan, (string Address, string Label)>();
        if (inline != null) AddInlines(inline, spans, links, false, false, false, null, open);
        var text = Text(spans.ToArray()).FontSize(16).LineHeight(26).Color(Design.Ink).Wrap();
        if (open != null && links.Count > 0)
        {
            int index = 0;
            foreach (var span in text.Spans)
            {
                if (span is not (HyperlinkSpan or InlineObjectSpan)) continue;
                var child = text.Children[index++];
                if (links.TryGetValue(span, out var target)) open.MarkdownLinkMenu(child, target.Address, target.Label);
            }
        }
        return text;
    }

    private static void AddInlines(ContainerInline children, List<TextSpan> spans,
        Dictionary<TextSpan, (string Address, string Label)> links, bool bold, bool italic, bool strike,
        LinkInline? link, Workspace? open)
    {
        if (children is LinkInline { IsImage: false } label &&
            label.FirstChild != null && label.All(part => part is LiteralInline or HtmlEntityInline))
        {
            AddText(label, LinkText(label));
            return;
        }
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
                AddInlines(emphasis, spans, links, bold || emphasis.DelimiterChar != '~' && emphasis.DelimiterCount >= 2,
                    italic || emphasis.DelimiterChar != '~' && emphasis.DelimiterCount % 2 == 1,
                    strike || emphasis.DelimiterChar == '~', link, open);
                continue;
            }
            if (inline is LinkInline hyperlink)
            {
                if (hyperlink.IsImage && open?.MarkdownImage(hyperlink, link?.Url) is { } image)
                {
                    spans.Add(InlineObject(image, hyperlink.Title ?? hyperlink.Url ?? ""));
                    continue;
                }
                AddInlines(hyperlink, spans, links, bold, italic, strike, hyperlink, open);
                continue;
            }
            if (inline is ContainerInline nested)
            {
                AddInlines(nested, spans, links, bold, italic, strike, link, open);
                continue;
            }
            string text = inline switch
            {
                LiteralInline literal => literal.Content.ToString(), CodeInline code => code.Content,
                LineBreakInline => "\n", AutolinkInline auto => auto.Url,
                HtmlEntityInline entity => entity.Transcoded.ToString(), HtmlInline html => html.Tag,
                _ => inline.ToString() ?? ""
            };
            AddText(inline, text);
        }

        static string LinkText(LinkInline label) => string.Concat(label.Descendants().Select(item => item switch
        {
            LiteralInline part => part.Content.ToString(), CodeInline code => code.Content,
            HtmlEntityInline entity => entity.Transcoded.ToString(), _ => ""
        }));

        void AddText(Inline inline, string text)
        {
            string? target = inline is AutolinkInline autolink ? autolink.Url : link?.Url;
            TextSpan span = Span(text);
            if (!string.IsNullOrWhiteSpace(target))
            {
                if (Uri.TryCreate(target, UriKind.Absolute, out var url) && WebLink(url) is { } web)
                    span = Hyperlink(text, () => { _ = UriLauncher.Open(web); });
                else if (open != null) span = Hyperlink(text, () => open.RunInConversation(() => open.OpenMessageLink(target)));
                if (span is HyperlinkSpan)
                {
                    string title = link == null || link == inline ? text : LinkText(link);
                    links[span] = (target, title.Length > 0 ? title : text);
                }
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
            void Show() => OpenImage(title, source);
            return Image(source).MaxWidth(Math.Max(1, window.Size.Width - 32)).MaxHeight(720).AccessibleName(title)
                .Focusable().Clickable(redirect ?? Show).ContextMenu(MarkdownImageMenu(Show, address));
        }
        if (MarkdownFile.Parse(address) is not { } file) return null;
        if (file.Network)
            return Text(title).Wrap().Focusable().Clickable(redirect ?? (() => OpenDestination(address)));
        if (file.Resolve(EditorDirectory ?? "", MarkdownHome, IsLocalHost) is not { } path) return Text(title).Wrap();
        return new ImageThumbnail(this, title, OriginalFile(path), Math.Clamp(window.Size.Width - 32, 1, 720),
            720, null, fitted: true, redirect).ContextMenu(MarkdownImageMenu(() => OpenImage(title, null, OriginalFile(path)), address));
    }

    private string? MarkdownHome => IsLocalHost ? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) : Common.HostHome;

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
        void Show() => OpenImage(title, chosen, vectorFallback: chosen == vector ? null : vector);
        return thumbnail.AccessibleName(title).Focusable().Clickable(redirect ?? Show)
            .ContextMenu(MarkdownImageMenu(Show, address.AbsoluteUri));
    }

    private async Task OpenMessageLink(string address)
    {
        if (ThreadAnchor.Parse(address) is { } anchor)
        {
            await OpenThreadAnchor(anchor);
            return;
        }
        if (MarkdownFile.Parse(address) is not { } file) return;
        string session = SessionId;
        var machine = connection;
        if (file.Resolve(EditorDirectory ?? "", MarkdownHome, IsLocalHost) is not { } path)
        {
            Error = L("member.unavailable");
            return;
        }
        var title = Path.GetFileName(path.Replace('\\', '/'));
        if (IsImagePath(path))
        {
            OpenImage(title, null, OriginalFile(path));
            return;
        }
        string? body = null;
        var response = await Query("read_file_preview", new() { ["path"] = path });
        if (Unmounted.IsCancellationRequested || machine != connection || session != SessionId) return;
        if (Field(response, "type") == "file_bytes")
        {
            try { body = new UTF8Encoding(false, true).GetString(Convert.FromBase64String(Field(response, "content"))); }
            catch (Exception ex) when (ex is DecoderFallbackException or FormatException) { }
        }
        _ = SettingsDialog(title, close =>
        {
            Node preview = AttachmentPreview(path);
            if (body != null) preview = Column(Text(body).Font(CodeFont).Wrap().Selectable(), preview).Gap(6);
            return Column(ScrollView(preview).MaxHeight(Math.Clamp(window.Size.Height * .75f - 112, 64, 400)),
                Button(L("image_viewer.close"), () => close(false)).AlignSelf(Align.End))
                .Gap(12).AlignItems(Align.Stretch);
        }, closeButton: false, wide: true);
    }

    private async Task OpenThreadAnchor(ThreadAnchor anchor, bool beside = false)
    {
        var owner = paneOwner ?? this;
        var (thread, machine, position) = anchor;
        bool Here() => machine == null || machine == HostId || machine == (string?)Hosting?["host_id"];
        if (Here() && ThreadMeta(thread) == null)
        {
            var client = connection;
            int access = owner.threadAccessRevision;
            int navigation = owner.navigationVersion;
            string session = SessionId;
            bool Changed() => Unmounted.IsCancellationRequested || client != connection ||
                owner.threadAccessRevision != access || session != SessionId || navigation != owner.navigationVersion;
            if (Field(Scope, "type") == "full")
            {
                var moved = await Query("moved_thread", new() { ["thread_id"] = thread });
                if (Changed()) return;
                machine = (string?)moved?["content"];
            }
            if (Here())
            {
                var family = await Request("query", "thread_family", SessionFields(thread), onError: static _ => { });
                if (Changed()) return;
                if (Entries(family?["content"]?["sessions"]).FirstOrDefault(meta => Field(meta, "id") == thread) is not { } row)
                {
                    Error = L("control.anchor_missing");
                    return;
                }
                owner.browsedThreads[thread] = row;
                owner.IndexRevision++;
            }
        }
        if (beside && (Design.CompactFor(window) || mountedDock?.CoversChat == true) && SideDockOpen)
            CloseTool();
        if (Here() && beside && position == null && !Design.CompactFor(window) &&
            (owner.PaneList.Any(p => p.Thread.SessionId == thread) || owner.CanSplitPane(owner.ActivePane, false)))
            owner.OpenBeside(thread);
        else if (Here()) OpenAtEntry(thread, position is { } at ? "#" + at : null);
        else if (OperatingSystem.IsBrowser()) Error = L("chat.remote_thread_native");
        else if (owner.ActivateRemoteThread is { } activate) activate(machine!, thread, position);
        else owner.OpenMachineChooser();
    }

    private static Uri? WebLink(Uri? uri) => uri?.Scheme is "https" or "http" or "mailto" ? uri : null;
}
