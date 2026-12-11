#if TCODE_BROWSER || (TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS)
using Fuju;
using Fuju.Typography;

namespace Tcode;

/// <summary>Matches the bundled interface face the original font database selects on Linux and Web.</summary>
internal sealed class BundledTextSystem(ITextSystem backend) : ITextSystem
{
    // The original FontDB matches faces by their OS/2 weight. Tcode supplies one DM Sans file
    // with a nominal weight of 400. Applying its wght axis here changes both ink and advances.
    internal Func<string?>? InterfaceFamily { get; set; }

    public FontId ResolveFont(in FontDescriptor descriptor)
    {
        var request = descriptor.Family is "DM Sans" or "DM Sans 9pt"
            ? descriptor with { Weight = 400 } : descriptor;
        FontId face = backend.ResolveFont(request);
        if (InterfaceFamily?.Invoke() is { Length: > 0 } systemFamily &&
            (string.IsNullOrEmpty(request.Family) || face == backend.ResolveFont(request with { Family = null })))
            return backend.ResolveFont(request with { Family = systemFamily });
        return face;
    }

    public void AddFont(ReadOnlySpan<byte> data) => backend.AddFont(data);
    public FontMetrics GetFontMetrics(FontId font, float size) => backend.GetFontMetrics(font, size);
    public void ShapeRun(ReadOnlySpan<char> text, in ShapingRun run, GlyphBuffer output) =>
        backend.ShapeRun(text, run, output);
    public GlyphBitmap RasterizeGlyph(FontId font, ushort glyph, float size, float scale, float subpixelX) =>
        backend.RasterizeGlyph(font, glyph, size, scale, subpixelX);
    public ColorGlyphBitmap RasterizeColorGlyph(FontId font, ushort glyph, float size, float scale, float subpixelX, Color foreground) =>
        backend.RasterizeColorGlyph(font, glyph, size, scale, subpixelX, foreground);
}
#endif
