#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
using System.Runtime.InteropServices;
using Fuju.Typography;

namespace Tcode;

/// <summary>Shapes with Fuju and supplies the bundled Linux faces’ original Swash coverage.</summary>
internal sealed unsafe partial class LinuxTextSystem(ITextSystem backend) : BundledTextSystem(backend), IDisposable
{
    private readonly List<(FontFaceInfo Info, nint Face)> faces = [];
    private readonly Dictionary<FontId, (nint Face, bool Slant)> selected = [];
    private bool resolvedSystemMono;
    private byte[]? lastCoverage;
    private byte[]? lastRgb;

    [StructLayout(LayoutKind.Sequential)]
    private struct Mask { public byte* Pixels; public int Width, Height, Left, Top; }

    [LibraryImport("tcode_fuju_text", EntryPoint = "tcode_text_open")]
    private static partial nint Open(byte* data, nuint length, uint index);
    [LibraryImport("tcode_fuju_text", EntryPoint = "tcode_text_close")]
    private static partial void Close(nint face);
    [LibraryImport("tcode_fuju_text", EntryPoint = "tcode_text_lcd_mask")]
    [return: MarshalAs(UnmanagedType.I1)]
    private static partial bool Rasterize(nint face, ushort glyph, float deviceSize, float subpixel,
        [MarshalAs(UnmanagedType.I1)] bool slant, out Mask mask);

    public override void AddFont(ReadOnlySpan<byte> data)
    {
        base.AddFont(data);
        foreach (var info in FontFaceInfo.Read(data))
        {
            if (info.Family is not ("DM Sans" or "DM Sans 9pt" or "Lilex" or "DejaVu Sans Mono")) continue;
            fixed (byte* pointer = data)
            {
                nint face = Open(pointer, (nuint)data.Length, (uint)info.Index);
                if (face != 0) faces.Add((info, face));
            }
        }
    }

    public override FontId ResolveFont(in FontDescriptor descriptor)
    {
        if (descriptor.Family == "DejaVu Sans Mono" && !resolvedSystemMono)
        {
            resolvedSystemMono = true;
            LinuxMonoFont.LoadInto(this);
        }
        FontId id = base.ResolveFont(descriptor);
        int best = int.MaxValue;
        foreach (var (info, face) in faces)
        {
            if (descriptor.Family != info.Family && descriptor.Family != info.LegacyFamily) continue;
            int distance = (descriptor.Italic == info.Italic ? 0 : 10000) + Math.Abs(info.Weight - descriptor.Weight);
            if (distance >= best) continue;
            best = distance;
            selected[id] = (face, descriptor.Italic && !info.Italic);
        }
        return id;
    }

    public override GlyphBitmap RasterizeGlyph(FontId font, ushort glyph, float size, float scale, float subpixelX)
    {
        lastRgb = lastCoverage = null;
        if (!selected.TryGetValue(font, out var face) ||
            !Rasterize(face.Face, glyph, size * scale, subpixelX / scale, face.Slant, out var mask))
            return base.RasterizeGlyph(font, glyph, size, scale, subpixelX);
        int length = checked(mask.Width * mask.Height);
        var rgb = new ReadOnlySpan<byte>(mask.Pixels, checked(length * 4)).ToArray();
        var coverage = new byte[length];
        for (int i = 0; i < length; i++)
        {
            int offset = i * 4;
            coverage[i] = rgb[offset + 1];
            rgb[offset + 3] = Math.Max(rgb[offset], Math.Max(rgb[offset + 1], rgb[offset + 2]));
        }
        lastRgb = rgb;
        lastCoverage = coverage;
        return new GlyphBitmap(mask.Width, mask.Height, mask.Left, mask.Top, coverage);
    }

    internal byte[]? TakeRgb(ReadOnlySpan<byte> upload)
    {
        if (lastCoverage == null || upload.Length != lastCoverage.Length || !upload.Overlaps(lastCoverage, out int offset) || offset != 0)
            return null;
        var rgb = lastRgb;
        lastRgb = lastCoverage = null;
        return rgb;
    }

    public void Dispose()
    {
        foreach (var (_, face) in faces) Close(face);
        faces.Clear();
        selected.Clear();
        lastRgb = lastCoverage = null;
    }
}
#endif
