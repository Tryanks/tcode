using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using AngleSharp;
using AngleSharp.Css;
using AngleSharp.Css.Dom;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
using Fuju.Theming;
using static Fuju.UI;
using Node = Fuju.Node;

namespace Tcode;

public sealed partial class Workspace
{
    private const int VisualBytes = 512 * 1024;

    private sealed class VisualCard(Workspace owner, JsonObject input, bool running) : Component
    {
        private readonly Signal<string> content = new(Field(input, "html"));
        private readonly Signal<string> failure = new("");
        private readonly Signal<int> width = new(0);
        private int measured;

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            var size = base.MeasureContent(pass, constraints, padding);
            int viewport = Math.Clamp((int)Math.Floor(size.Width), 0, 2048);
            if (viewport > 0 && viewport != measured && WindowHost is { } host)
            {
                measured = viewport;
                host.AppWindow.Post(() => { if (IsMounted) width.Value = measured; });
            }
            return size;
        }

        protected override Node Build()
        {
            string path = Field(input, "path").Trim();
            string title = Field(input, "title").Trim();
            if (Encoding.UTF8.GetByteCount(content.Peek()) > VisualBytes) return Text(TooLarge()).Wrap();
            if (string.IsNullOrWhiteSpace(content.Peek()) && !running && path.Length != 0 && owner.connection is { } machine)
                _ = ReadVisual(machine, path, Unmounted);
            return Dynamic(() =>
            {
                if (failure.Value.Length != 0) return Text(failure.Value).Wrap().Selectable().Color(Design.Negative);
                string html = content.Value;
                if (string.IsNullOrWhiteSpace(html)) return Text(owner.L("chat.visualize_building"));
                int viewport = width.Value == 0 ? Math.Clamp((int)owner.window.Size.Width - 32, 240, 720) : width.Value;
                Node page;
                try { page = RenderVisual(html, owner.window.Theme, viewport, owner); }
                catch (Exception error) when (error is not OutOfMemoryException)
                {
                    page = Text(Unreadable(title, error.Message)).Color(Design.Negative).Wrap().Selectable();
                }
                var rows = Column(page.AccessibleName(title)).AlignItems(Align.Stretch).Gap(4);
                var actions = Row().AlignItems(Align.Center).Gap(6);
                if (html.Contains("<script", StringComparison.OrdinalIgnoreCase))
                    actions.Add(Text(owner.L("chat.visualize_static")).FontSize(12).Color(Design.Muted).Wrap().Grow());
                else actions.Add(Spacer().Grow());
                actions.Add(owner.CopyMessage(() => html, label: "chat.copy_html"));
                rows.Add(actions);
                return rows.ContextMenu(MenuFlyoutItem(owner.L("chat.copy_html"), () =>
                {
                    if (owner.window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(html);
                }));
            });
        }

        private string TooLarge() => owner.L("chat.visualize_too_large")
            .Replace("%{path}", Subject(input, "path", "title")).Replace("%{limit}", "512 KiB");

        private string Unreadable(string path, string why) => owner.L("chat.visualize_unreadable")
            .Replace("%{path}", path).Replace("%{error}", why);

        private async Task ReadVisual(Connection machine, string path, CancellationToken cancel)
        {
            try
            {
                string html = await VisualFiles.Read(machine, path, cancel).ConfigureAwait(false);
                owner.window.Post(() =>
                {
                    if (cancel.IsCancellationRequested) return;
                    if (string.IsNullOrWhiteSpace(html)) failure.Value = Unreadable(path, owner.L("tools.no_output"));
                    else content.Value = html;
                });
            }
            catch (Exception error) when (error is not OutOfMemoryException)
            {
                if (cancel.IsCancellationRequested) return;
                owner.window.Post(() =>
                {
                    if (cancel.IsCancellationRequested) return;
                    failure.Value = error switch
                    {
                        OverflowException => TooLarge(),
                        DecoderFallbackException => owner.L("chat.visualize_not_text").Replace("%{path}", path),
                        _ => Unreadable(path, error.Message)
                    };
                });
            }
        }
    }

    private static class VisualFiles
    {
        internal static async Task<string> Read(Connection machine, string path, CancellationToken cancel)
        {
            using var bytes = new VisualBuffer();
            await machine.CopyOriginalAsync(new JsonObject { ["type"] = "file", ["path"] = path }, bytes, cancel).ConfigureAwait(false);
            return new UTF8Encoding(false, true).GetString(bytes.GetBuffer(), 0, (int)bytes.Length);
        }
    }

    private sealed class VisualBuffer : MemoryStream
    {
        public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancel = default)
        {
            if (Length + buffer.Length > VisualBytes) throw new OverflowException();
            return base.WriteAsync(buffer, cancel);
        }
    }

    internal static Node RenderVisual(string html, Theme theme, int width, Workspace? owner = null)
    {
        if (Encoding.UTF8.GetByteCount(html) > VisualBytes) return Column();
        var device = new DefaultRenderDevice
        {
            DeviceWidth = width, ViewPortWidth = width,
            Preferences = new Dictionary<string, string> { ["prefers-color-scheme"] = theme.IsDark ? "dark" : "light" }
        };
        using var context = BrowsingContext.New(Configuration.Default.WithCss().WithRenderDevice(device));
        using var document = new HtmlParser(new HtmlParserOptions(), context).ParseDocument(html);
        if (document.Body == null) return Column();
        var palette = VisualPalette(theme);
        var defaults = document.CreateElement("style");
        defaults.TextContent = ":root{" + string.Join(";", palette.Select(kv => kv.Key + ":" + kv.Value)) +
            "} body{color:var(--foreground);margin:0;font-size:14px} table{width:100%}";
        document.Head?.Prepend(defaults);
        var renderer = new VisualRenderer(palette, width, owner);
        return renderer.Element(document.Body, 0) ?? Column();
    }

    private static Dictionary<string, string> VisualPalette(Theme theme)
    {
        string Css(Fuju.Color c) => $"#{(int)Math.Round(c.R * 255):X2}{(int)Math.Round(c.G * 255):X2}{(int)Math.Round(c.B * 255):X2}{(int)Math.Round(c.A * 255):X2}";
        return new()
        {
            ["--background"] = Css(theme.Get(FluentColors.SolidBackgroundFillColorBase)),
            ["--foreground"] = Css(theme.Get(FluentColors.TextFillColorPrimary)),
            ["--muted-foreground"] = Css(theme.Get(FluentColors.TextFillColorSecondary)),
            ["--card"] = Css(theme.Get(FluentColors.SystemFillColorSolidNeutralBackground)),
            ["--muted"] = Css(theme.Get(FluentColors.SystemFillColorSolidNeutralBackground)),
            ["--border"] = Css(theme.Get(FluentColors.ControlStrokeColorDefault)),
            ["--primary"] = Css(theme.Get(FluentColors.AccentFillColorDefault)),
            ["--accent"] = Css(theme.Get(FluentColors.AccentFillColorDefault)),
            ["--destructive"] = Css(theme.Get(FluentColors.SystemFillColorCritical)),
            ["--success"] = Css(theme.Get(FluentColors.SystemFillColorSuccess)),
            ["--warning"] = Css(theme.Get(FluentColors.SystemFillColorCaution)),
            ["--info"] = Css(theme.Get(FluentColors.SystemFillColorAttention)),
            ["--chart-1"] = theme.IsDark ? "#60a5fa" : "#2563eb", ["--chart-2"] = theme.IsDark ? "#2dd4bf" : "#0d9488",
            ["--chart-3"] = theme.IsDark ? "#fbbf24" : "#d97706", ["--chart-4"] = theme.IsDark ? "#a78bfa" : "#7c3aed",
            ["--chart-5"] = theme.IsDark ? "#f472b6" : "#db2777", ["--chart-6"] = theme.IsDark ? "#4ade80" : "#16a34a",
            ["--font-sans"] = "sans-serif", ["--font-mono"] = "monospace", ["--radius"] = "4px"
        };
    }

    private sealed class VisualRenderer(Dictionary<string, string> palette, int width, Workspace? owner)
    {
        private int nodes;
        private static readonly HashSet<string> Hidden = ["base", "head", "script", "style", "template", "noscript",
            "link", "meta", "iframe", "object", "embed", "audio", "video", "source", "foreignObject"];
        private static readonly HashSet<string> Inline = ["span", "a", "b", "strong", "i", "em", "code", "small", "br",
            "u", "s", "del", "sup", "sub", "label", "abbr", "time", "mark"];

        internal Node? Element(IElement e, int depth)
        {
            if (depth > 64 || nodes++ >= 4000 || Hidden.Contains(e.LocalName) || e.HasAttribute("hidden")) return null;
            var css = e.ComputeCurrentStyle();
            string Get(string name) => css.GetPropertyValue(name).Trim();
            var display = Get("display");
            if (display == "none" || Get("visibility") == "hidden") return null;
            Node? node;
            switch (e.LocalName)
            {
                case "svg":
                    node = Svg(e);
                    break;
                case "img":
                    node = Raster(e);
                    break;
                case "hr":
                    node = Separator();
                    break;
                case "table":
                    var rows = e.QuerySelectorAll("tr").Where(row => row.Closest("table") == e).Take(512).ToArray();
                    int count = Math.Clamp(rows.Select(row => row.Children.Length).DefaultIfEmpty(1).Max(), 1, 32);
                    var table = Grid(Enumerable.Repeat(Star, count).ToArray()).Gap(5);
                    for (int row = 0; row < rows.Length; row++)
                    {
                        int column = 0;
                        foreach (var cell in rows[row].Children.Take(count))
                        {
                            if (Element(cell, depth + 1) is { } built) table.Add(built.Cell(column, row));
                            column++;
                        }
                    }
                    node = table;
                    break;
                default:
                    bool items = display is "flex" or "inline-flex" or "grid" or "inline-grid";
                    var children = Children(e, depth, Get("white-space").StartsWith("pre") || e.LocalName == "pre", items);
                    float gap = Pixels(Get("gap")) ?? 0;
                    node = display switch
                    {
                        "grid" or "inline-grid" => Grid(GridTracks(Get("grid-template-columns"), children.Count, gap), children.ToArray()).Gap(gap),
                        "flex" or "inline-flex" => Flex(children, Get, gap),
                        _ => Column(children.ToArray()).Gap(gap).AlignItems(Align.Stretch)
                    };
                    break;
            }
            if (node == null) return null;
            if (Pixels(Get("width")) is { } w) node.Width(Math.Clamp(w, 0, width));
            if (Pixels(Get("height")) is { } h) node.Height(Math.Clamp(h, 0, 2048));
            if (Pixels(Get("font-size")) is { } size) node.FontSize(Math.Clamp(size, 6, 96));
            var weight = Get("font-weight");
            if (int.TryParse(weight, out int bold)) node.FontWeight(Math.Clamp(bold, 1, 1000));
            else if (weight == "bold" || e.LocalName == "th") node.FontWeight(700);
            if (Get("font-style") == "italic") node.Italic();
            if (Get("font-family").Contains("mono", StringComparison.OrdinalIgnoreCase)) node.Font(CodeFont);
            if (Paint(Get("color")) is { } ink) node.Foreground(ink);
            if (Paint(Get("background-color")) is { A: > 0 } fill) node.Background(fill);
            if (Pixels(Get("border-top-width")) is > 0 and var border && Paint(Get("border-top-color")) is { } stroke)
                node.Border(border, stroke);
            if (Pixels(Get("border-top-left-radius")) is { } radius) node.CornerRadius(radius);
            node.Padding(Pixels(Get("padding-left")) ?? 0, Pixels(Get("padding-top")) ?? 0,
                Pixels(Get("padding-right")) ?? 0, Pixels(Get("padding-bottom")) ?? 0);
            if (Get("flex-grow") is { Length: > 0 } flex && float.TryParse(flex, CultureInfo.InvariantCulture, out var grow) && grow > 0)
                node.Grow(grow);
            return node;
        }

        private static Node Flex(List<Node> children, Func<string, string> get, float gap)
        {
            var direction = get("flex-direction");
            bool column = direction.StartsWith("column", StringComparison.Ordinal);
            bool reverse = direction.EndsWith("-reverse", StringComparison.Ordinal);
            if (reverse) children.Reverse();
            var justify = get("justify-content") switch
            {
                "center" => Justify.Center,
                "space-between" => Justify.SpaceBetween,
                "flex-end" or "end" or "right" => reverse ? Justify.Start : Justify.End,
                _ => reverse ? Justify.End : Justify.Start
            };
            var align = get("align-items") switch
            {
                "flex-start" or "start" => Align.Start, "flex-end" or "end" => Align.End,
                "center" => Align.Center, "baseline" => Align.Baseline, _ => Align.Stretch
            };
            var horizontal = Pixels(get("column-gap")) ?? gap;
            var vertical = Pixels(get("row-gap")) ?? gap;
            if (!column && get("flex-wrap").StartsWith("wrap", StringComparison.Ordinal))
                return Wrap(children.ToArray()).Gap(horizontal, vertical).Justify(justify).AlignItems(align);
            return column ? Column(children.ToArray()).Gap(vertical).Justify(justify).AlignItems(align)
                : Row(children.ToArray()).Gap(horizontal).Justify(justify).AlignItems(align);
        }

        private List<Node> Children(IElement e, int depth, bool pre, bool items)
        {
            var result = new List<Node>();
            var inline = new List<TextSpan>();
            bool occupied = false;
            void Flush()
            {
                if (occupied) result.Add(Text(inline.ToArray()).Wrap().Selectable());
                inline.Clear();
                occupied = false;
            }
            void AddInline(INode child, bool bold, bool italic, bool code, int level)
            {
                if (level > 64 || nodes >= 4000) return;
                if (child is IText text)
                {
                    var value = pre ? text.Data : Regex.Replace(text.Data, @"\s+", " ");
                    var span = Span(value);
                    if (bold) span.Bold();
                    if (italic) span.Italic();
                    if (code) span.Font(CodeFont);
                    inline.Add(span);
                    occupied |= !string.IsNullOrWhiteSpace(value);
                }
                else if (child is IElement tag && !Hidden.Contains(tag.LocalName) && !tag.HasAttribute("hidden"))
                {
                    nodes++;
                    if (tag.LocalName == "br") { inline.Add(Span("\n")); return; }
                    var style = tag.ComputeCurrentStyle();
                    if (style.GetPropertyValue("display") == "none") return;
                    foreach (var part in tag.ChildNodes) AddInline(part, bold || tag.LocalName is "b" or "strong",
                        italic || tag.LocalName is "em" or "i", code || tag.LocalName == "code", level + 1);
                }
            }
            foreach (var child in e.ChildNodes)
            {
                if (child is IText || !items && child is IElement tag && Inline.Contains(tag.LocalName))
                    AddInline(child, false, false, false, depth);
                else if (child is IElement block && !Hidden.Contains(block.LocalName))
                {
                    Flush();
                    if (Element(block, depth + 1) is { } built) result.Add(built);
                }
            }
            Flush();
            return result;
        }

        private GridTrack[] GridTracks(string template, int cells, float gap)
        {
            var repeated = Regex.Match(template, @"repeat\(\s*(\d+|auto-fit|auto-fill)\s*,\s*(?:minmax\(\s*([\d.]+)px)?");
            if (repeated.Success)
            {
                var amount = int.TryParse(repeated.Groups[1].Value, out int n) ? n :
                    (int)((width + gap) / Math.Max(1, (Pixels(repeated.Groups[2].Value) ?? 160) + gap));
                return Enumerable.Repeat(Star, Math.Clamp(amount, 1, Math.Min(32, Math.Max(1, cells)))).ToArray();
            }
            return template.Split(' ', StringSplitOptions.RemoveEmptyEntries).DefaultIfEmpty("1fr").Take(32)
                .Select(track => track == "auto" ? Auto : Pixels(track) is { } px ? (GridTrack)px : Star).ToArray();
        }

        private Node? Svg(IElement element)
        {
            var svg = (IElement)element.Clone(true);
            svg.SetAttribute("xmlns", "http://www.w3.org/2000/svg");
            foreach (var child in svg.QuerySelectorAll("script,foreignObject,object,iframe,link")) child.Remove();
            foreach (var child in svg.QuerySelectorAll("*").Prepend(svg))
                foreach (var attr in child.Attributes.ToArray())
                    if (attr.Name.StartsWith("on", StringComparison.OrdinalIgnoreCase) ||
                        attr.LocalName == "href" && !attr.Value.StartsWith('#')) child.RemoveAttribute(attr.Name);
            var markup = svg.OuterHtml;
            foreach (var (key, value) in palette) markup = markup.Replace("var(" + key + ")", value);
            var view = Regex.Split(svg.GetAttribute("viewBox")?.Trim() ?? "", @"[\s,]+");
            float height = view.Length == 4 && Pixels(view[2]) is > 0 and var vw && Pixels(view[3]) is { } vh
                ? width * vh / vw : Pixels(svg.GetAttribute("height")) ?? 180;
            string label = svg.GetAttribute("aria-label") ?? svg.QuerySelector("title")?.TextContent ?? "SVG";
            var source = SvgSource.FromText(markup);
            var thumbnail = Image(source).Height(Math.Clamp(height, 12, 1200)).AccessibleName(label);
            return owner == null ? thumbnail : thumbnail.Focusable().Clickable(() => owner.OpenImage(label, source));
        }

        private Node? Raster(IElement image)
        {
            var src = image.GetAttribute("src") ?? "";
            int comma = src.IndexOf(',');
            if (comma > 0 && src[..comma].ToLowerInvariant() is "data:image/png;base64" or "data:image/jpeg;base64" or
                "data:image/gif;base64" or "data:image/webp;base64")
            {
                try
                {
                    var source = ImageSource.FromBytes(Convert.FromBase64String(src[(comma + 1)..]));
                    var label = image.GetAttribute("alt") ?? owner?.L("markdown.open_image") ?? "";
                    var thumbnail = Image(source).MaxHeight(1024).AccessibleName(label);
                    return owner == null ? thumbnail : thumbnail.Focusable().Clickable(() => owner.OpenImage(label, source));
                }
                catch (FormatException) { }
            }
            return image.GetAttribute("alt") is { Length: > 0 } alt ? Text(alt).Wrap() : null;
        }

        private static Fuju.Color? Paint(string value)
        {
            if (value.StartsWith('#'))
            {
                string hex = value[1..];
                if (hex.Length is 3 or 4) hex = string.Concat(hex.Select(c => new string(c, 2)));
                if (uint.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out uint rgb))
                    return hex.Length == 6 ? Fuju.Color.Hex(rgb) : hex.Length == 8 ? Fuju.Color.Argb((rgb >> 8) | (rgb << 24)) : null;
            }
            if (value.StartsWith("rgb") && value.IndexOf('(') is var open && open >= 0 && value.EndsWith(')'))
            {
                var parts = value[(open + 1)..^1].Split([',', ' ', '/'], StringSplitOptions.RemoveEmptyEntries);
                if (parts.Length is 3 or 4 && byte.TryParse(parts[0], out byte r) && byte.TryParse(parts[1], out byte g) &&
                    byte.TryParse(parts[2], out byte b))
                {
                    float alpha = parts.Length == 4 && float.TryParse(parts[3], CultureInfo.InvariantCulture, out float a) ? a : 1;
                    return Fuju.Color.Rgba(r, g, b, (byte)(255 * Math.Clamp(alpha, 0, 1)));
                }
            }
            return null;
        }

        private static float? Pixels(string? value)
        {
            if (string.IsNullOrEmpty(value)) return null;
            var number = value.EndsWith("px") ? value[..^2] : value;
            return float.TryParse(number, CultureInfo.InvariantCulture, out float n) && float.IsFinite(n) ? Math.Clamp(n, 0, 4096) : null;
        }
    }
}
