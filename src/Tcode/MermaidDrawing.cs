using System.Globalization;
using System.Text.RegularExpressions;
using System.Xml.Linq;
using Fuju.Imaging;
using Mermaider;
using Mermaider.Models;

namespace Tcode;

internal sealed partial record MermaidDrawing(string Svg, float Width, float Height)
{
    static MermaidDrawing()
    {
        using var font = typeof(MermaidDrawing).Assembly.GetManifestResourceStream("Tcode.Fonts.DMSans")!;
        var data = new byte[font.Length];
        font.ReadExactly(data);
        SvgFontFamilies.AddFontData(data);
    }

    internal static MermaidDrawing Render(string source, bool dark)
    {
        var svg = MermaidRenderer.RenderSvg(source, new RenderOptions
        {
            ParseMode = ParseMode.Strict,
            SanitizeMode = SanitizeMode.Strip,
            Style = DiagramStyle.Quiet,
            Transparent = true,
            Font = "DM Sans",
            FontSize = "16px",
            Bg = dark ? "#212121" : "#FFFFFF",
            Fg = dark ? "#F3F3F3" : "#222222",
            Accent = dark ? "#76B9FF" : "#005FB8",
            Line = dark ? "#C3C3C3" : "#565656"
        });
        var root = XElement.Parse(svg);
        var width = (float?)root.Attribute("width") ?? 0;
        var height = (float?)root.Attribute("height") ?? 0;
        if (!float.IsFinite(width) || !float.IsFinite(height) || width <= 0 || height <= 0 ||
            svg == MermaidRenderer.FallbackSvg)
            throw new FormatException("Mermaid");
        ResolveStyle(root);
        return new(root.ToString(SaveOptions.DisableFormatting), width, height);
    }

    private static void ResolveStyle(XElement root)
    {
        var variables = new Dictionary<string, string>();
        string Resolve(string value)
        {
            string before;
            do
            {
                before = value;
                value = Variable().Replace(value, match => variables.GetValueOrDefault(match.Groups[1].Value)
                    ?? (match.Groups[2].Success ? match.Groups[2].Value : match.Value));
                value = Blend().Replace(value, Mix);
            } while (value != before);
            return value;
        }

        void Define(string style)
        {
            foreach (Match match in Definition().Matches(style))
            {
                string value = Resolve(match.Groups[2].Value.Trim());
                if (!value.Contains("var(", StringComparison.Ordinal))
                    variables[match.Groups[1].Value] = value;
            }
        }

        if (root.Attribute("style") is { } defaults)
        {
            Define(defaults.Value);
            defaults.Remove();
        }
        foreach (var style in root.Elements(root.Name.Namespace + "style"))
        {
            Define(style.Value);
            style.Value = Definition().Replace(style.Value, "");
        }
        foreach (var attribute in root.Descendants().Attributes())
            if (attribute.Name.LocalName is "fill" or "stroke" or "stop-color" or "color" or "font-size" or "style")
                attribute.Value = Resolve(attribute.Value);
    }

    private static string Mix(Match match)
    {
        var culture = CultureInfo.InvariantCulture;
        if (!float.TryParse(match.Groups[2].Value, NumberStyles.Float, culture, out float percent)) return match.Value;
        float ratio = Math.Clamp(percent / 100, 0, 1);
        int Channel(int at)
        {
            int first = int.Parse(match.Groups[1].ValueSpan.Slice(at, 2), NumberStyles.HexNumber, culture);
            int last = int.Parse(match.Groups[3].ValueSpan.Slice(at, 2), NumberStyles.HexNumber, culture);
            return (int)Math.Round(first * ratio + last * (1 - ratio));
        }
        return $"#{Channel(0):X2}{Channel(2):X2}{Channel(4):X2}";
    }

    [GeneratedRegex(@"(--[\w-]+)\s*:\s*([^;}]+);?")]
    private static partial Regex Definition();
    [GeneratedRegex(@"var\((--[\w-]+)(?:,\s*([^()]+))?\)")]
    private static partial Regex Variable();
    [GeneratedRegex(@"color-mix\(in srgb,\s*#([\da-fA-F]{6})\s+([\d.]+)%,\s*#([\da-fA-F]{6})\)")]
    private static partial Regex Blend();
}
