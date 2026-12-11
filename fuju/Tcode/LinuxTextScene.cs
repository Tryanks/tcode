#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
using System.Numerics;
using Fuju;
using Fuju.Graphics;

namespace Tcode;

internal sealed partial class LinuxTextRenderer
{
    // Each RGB companion follows the lifetime of Fuju’s Alpha8 atlas, including slot reuse.
    private sealed class MaskPage(PixelSize size)
    {
        internal readonly PixelSize Size = size;
        internal TextureId Rgb;
        internal readonly HashSet<Rect> Glyphs = [];
    }

    private readonly Dictionary<TextureId, MaskPage> pages = [];
    private Scene output = new();
    private Scene? capture;
    private bool previousConverted;

    // The viewer samples the original texels at any zoom. Its layer identifies those
    // sprites even when Fuju retains a frame or another node uploaded the bitmap first.
    internal static readonly EffectShader PictureSampler = new(EffectShader.CurrentContract,
        "fn fuju_effect(input: EffectInput) -> vec4<f32> { return fuju_input0(input.position); }"u8, [], []);
    internal static readonly EffectPass PicturePass = EffectPass.Shader(PictureSampler, 0, 0, input0: EffectSource.Content);

    private sealed class PictureTexture(PixelSize size)
    {
        internal readonly PixelSize Size = size;
        internal TextureId OriginalLevel;
    }

    private readonly Dictionary<TextureId, PictureTexture> mipmappedPictures = [];

    private bool hasPictureCopies;

    private TextureId OriginalLevelOf(TextureId texture)
    {
        if (!mipmappedPictures.TryGetValue(texture, out var image)) return texture;
        if (image.OriginalLevel.Value != 0) return image.OriginalLevel;

        // The public renderer can read a texture through a 1:1 scene. Limit the
        // staging buffer even when the original photograph fills the device limit.
        var size = image.Size;
        int stride = checked(size.Width * 4);
        int rows = Math.Clamp(4 * 1024 * 1024 / stride, 1, size.Height);
        var buffer = System.Buffers.ArrayPool<byte>.Shared.Rent(stride * rows);
        TextureId original = default;
        try
        {
            original = inner.CreateTexture(size, TextureFormat.Rgba8Premultiplied, false);
            var read = new Scene();
            for (int top = 0; top < size.Height; top += rows)
            {
                int height = Math.Min(rows, size.Height - top);
                var band = new PixelSize(size.Width, height);
                read.Clear();
                read.Add(new PolySprite { Texture = texture, Tint = Color.White, Nearest = 1,
                    Source = new Rect(0, top, size.Width, height), Bounds = new Rect(0, 0, size.Width, height) });
                read.Finish();
                var pixels = buffer.AsSpan(0, stride * height);
                inner.RenderToPixels(read, band, Color.Transparent, pixels);
                inner.UpdateTexture(original, 0, top, size.Width, height, pixels);
            }
            hasPictureCopies = true;
            return image.OriginalLevel = original;
        }
        catch
        {
            if (original.Value != 0) inner.DestroyTexture(original);
            throw;
        }
        finally { System.Buffers.ArrayPool<byte>.Shared.Return(buffer); }
    }

    private void ReleasePictureCopies()
    {
        if (!hasPictureCopies) return;
        foreach (var image in mipmappedPictures.Values)
        {
            if (image.OriginalLevel.Value == 0) continue;
            inner.DestroyTexture(image.OriginalLevel);
            image.OriginalLevel = default;
        }
        hasPictureCopies = false;
    }

    private static bool PictureLayer(Scene source, uint number)
    {
        if (number == 0) return false;
        var definition = source.LayerEffects[(int)number - 1];
        return definition.PassCount == 1 && source.EffectPasses[definition.PassStart].Shader == PictureSampler;
    }

    internal static readonly EffectShader Lcd = new(EffectShader.CurrentContract, """
        // Contrast/gamma model from Microsoft Terminal's DirectWrite renderer.
        // Copyright (c) Microsoft Corporation. Licensed under the MIT license.
        fn fuju_effect(input: EffectInput) -> vec4<f32> {
            let mask = fuju_input0(input.position).rgb;
            let backdrop = fuju_input1(input.position);
            let color = fuju_param(0);
            let brightness = dot(color.rgb, vec3<f32>(0.30, 0.59, 0.11));
            let contrast = 0.5 * clamp(4.0 * (0.75 - brightness), 0.0, 1.0);
            let a = mask * (contrast + 1.0) / (mask * contrast + 1.0);
            let gamma = vec4<f32>(0.1469, -0.8911, 1.4644, -0.3234) * vec4<f32>(65536.0 / 65025.0, 256.0 / 255.0, 65536.0 / 65025.0, 256.0 / 255.0);
            let coverage = color.a * (a + a * (1.0 - a) * ((gamma.x * color.rgb + gamma.y) * a + gamma.z * color.rgb + gamma.w));
            return vec4<f32>(mix(backdrop.rgb, color.rgb, coverage), 1.0);
        }
        """u8, [], []);
    private static readonly EffectPass[] LcdPass = [EffectPass.Shader(Lcd, paramCount: 1,
        input0: EffectSource.Content, input1: EffectSource.Backdrop)];

    public TextureId CreateTexture(PixelSize size, TextureFormat format) => CreateTexture(size, format, false);

    public TextureId CreateTexture(PixelSize size, TextureFormat format, bool mipmapped)
    {
        var id = inner.CreateTexture(size, format, mipmapped);
        if (mipmapped && format == TextureFormat.Rgba8Premultiplied) mipmappedPictures.Add(id, new(size));
        if (format == TextureFormat.Alpha8) pages.Add(id, new MaskPage(size));
        return id;
    }

    public void UpdateTexture(TextureId texture, int x, int y, int width, int height, ReadOnlySpan<byte> pixels)
    {
        inner.UpdateTexture(texture, x, y, width, height, pixels);
        if (mipmappedPictures.TryGetValue(texture, out var picture) && picture.OriginalLevel.Value != 0)
            inner.UpdateTexture(picture.OriginalLevel, x, y, width, height, pixels);
        if (!pages.TryGetValue(texture, out var page)) return;
        var rect = new Rect(x, y, width, height);
        // Fuju can reuse an evicted slot for a different size or a grayscale fallback.
        page.Glyphs.RemoveWhere(source => source.Intersects(rect));
        var rgb = fonts.TakeRgb(pixels);
        if (rgb is null) return;
        if (page.Rgb.Value == 0) page.Rgb = inner.CreateTexture(page.Size, TextureFormat.Rgba8Premultiplied);
        inner.UpdateTexture(page.Rgb, x, y, width, height, rgb);
        page.Glyphs.Add(rect);
    }

    public void DestroyTexture(TextureId texture)
    {
        if (mipmappedPictures.Remove(texture, out var picture) && picture.OriginalLevel.Value != 0)
            inner.DestroyTexture(picture.OriginalLevel);
        if (pages.Remove(texture, out var page) && page.Rgb.Value != 0) inner.DestroyTexture(page.Rgb);
        inner.DestroyTexture(texture);
    }

    public void Render(Scene scene, Color clear) => inner.Render(Compose(scene, clear), clear);

    public void Render(Scene scene, Color clear, FrameDamage damage)
    {
        if (damage.IsUnchanged) inner.Render(previousConverted ? output : scene, clear, damage);
        else inner.Render(Compose(scene, clear), clear, damage);
    }

    public void RenderToPixels(Scene scene, PixelSize size, Color clear, Span<byte> rgba)
    {
        // Readback (including previews) must not replace the presented frame retained for damage tracking.
        Scene previous = output;
        bool converted = previousConverted;
        output = capture ??= new Scene();
        try { inner.RenderToPixels(Compose(scene, clear, presenting: false), size, clear, rgba); }
        finally { output = previous; previousConverted = converted; }
    }

    private Scene Compose(Scene source, Color clear, bool presenting = true)
    {
        previousConverted = false;
        // RGB masks require a known opaque backdrop, with no unrepresented path clipping.
        bool lcd = clear.A == 1 && !source.MonoSprites.IsEmpty && inner.SupportsEffect(Lcd);
        bool picture = false;
        foreach (var pass in source.EffectPasses)
            if (pass.Shader == PictureSampler) { picture = true; break; }
        if (!picture && presenting) ReleasePictureCopies();
        if ((!lcd && !picture) || !source.LayerMasks.IsEmpty) return source;
        output.Clear();
        foreach (var clip in source.Clips[1..]) output.AddClip(clip);
        foreach (var effect in source.LayerEffects) CopyEffect(source, effect);
        CopyLayer(source, 0, lcd, false);
        output.Finish();
        previousConverted = true;
        return output;
    }

    private void CopyLayer(Scene source, int index, bool lcd, bool picture)
    {
        var layer = source.Layers[index];
        foreach (var batch in source.Batches.Slice(layer.BatchStart, layer.BatchCount))
        {
            switch (batch.Kind)
            {
                case PrimitiveKind.Quad:
                    foreach (var quad in source.Quads.Slice(batch.Start, batch.Count)) output.Add(quad);
                    break;
                case PrimitiveKind.MonoSprite:
                    var glyphs = source.MonoSprites.Slice(batch.Start, batch.Count);
                    if (lcd && index == 0 && pages.TryGetValue(batch.Texture, out var page) && page.Rgb.Value != 0)
                        AddGlyphs(glyphs, page);
                    else foreach (var glyph in glyphs) output.Add(glyph);
                    break;
                case PrimitiveKind.Shadow:
                    foreach (var shadow in source.Shadows.Slice(batch.Start, batch.Count)) output.Add(shadow);
                    break;
                case PrimitiveKind.Underline:
                    foreach (var line in source.Underlines.Slice(batch.Start, batch.Count)) output.Add(line);
                    break;
                case PrimitiveKind.PolySprite:
                    foreach (var sprite in source.PolySprites.Slice(batch.Start, batch.Count))
                    {
                        var drawn = sprite;
                        if (picture) drawn.Texture = OriginalLevelOf(sprite.Texture);
                        output.Add(drawn);
                    }
                    break;
                case PrimitiveKind.Path:
                    foreach (var path in source.PathFills.Slice(batch.Start, batch.Count)) CopyPath(source, path);
                    break;
                case PrimitiveKind.Layer:
                    foreach (var composite in source.LayerComposites.Slice(batch.Start, batch.Count))
                    {
                        bool samplesOriginal = PictureLayer(source, composite.Effect);
                        if (samplesOriginal)
                        {
                            CopyLayer(source, (int)composite.Source, lcd, true);
                            continue;
                        }
                        output.PushLayer(new LayerOptions { Clip = composite.Clip, Effect = composite.Effect,
                            Opacity = composite.Opacity, HasShape = (composite.Flags & LayerComposite.ShapeFlag) != 0,
                            Shape = new ClipRect { Bounds = composite.Bounds, CornerRadii = composite.CornerRadii } });
                        CopyLayer(source, (int)composite.Source, lcd, picture);
                        output.PopLayer();
                    }
                    break;
            }
        }
    }

    private void CopyPath(Scene source, PathFill path)
    {
        var pieces = source.PathPieces.Slice((int)path.PieceStart, (int)path.PieceCount);
        int points = 0, paints = 0;
        foreach (var piece in pieces) { points += (int)piece.VertexCount; paints += (int)piece.PaintCount; }
        var vertices = source.PathVertices.Slice((int)path.VertexStart, points);
        var fill = source.PathPaints.Slice((int)path.PaintStart, paints);
        output.Add(path, pieces, vertices, fill, paints == 0 ? default : source.PathStops);
    }

    private void CopyEffect(Scene source, LayerEffectData effect)
    {
        var passes = new EffectPass[effect.PassCount];
        var parameters = source.EffectParameters;
        for (int i = 0; i < passes.Length; i++)
        {
            var pass = source.EffectPasses[effect.PassStart + i];
            passes[i] = pass.Kind switch
            {
                SceneEffectPass.CompositeKind => EffectPass.Composite(pass.Input0, pass.Input1),
                SceneEffectPass.BlurKind => EffectPass.Blur(pass.Value / effect.LogicalScale, pass.Input0),
                _ => EffectPass.Shader(pass.Shader!, pass.ParamStart, pass.ParamCount, pass.Input0, pass.Input1,
                    pass.Value / effect.LogicalScale, pass.ScaleDivisor)
            };
        }
        output.AddLayerEffect(passes, parameters, effect.LogicalScale);
    }

    private void AddGlyphs(ReadOnlySpan<MonoSprite> sprites, MaskPage page)
    {
        int at = 0;
        while (at < sprites.Length)
        {
            var first = sprites[at++];
            if (!page.Glyphs.Contains(first.Source)) { output.Add(first); continue; }
            var color = first.Color;
            var effect = output.AddLayerEffect(LcdPass, [new Vector4(color.R, color.G, color.B, color.A)]);
            output.PushLayer(new LayerOptions { Effect = effect, Opacity = 1 });
            AddMask(first, page.Rgb);
            while (at < sprites.Length && sprites[at].Color == color && page.Glyphs.Contains(sprites[at].Source))
                AddMask(sprites[at++], page.Rgb);
            output.PopLayer();
        }
    }

    private void AddMask(MonoSprite sprite, TextureId texture) => output.Add(new PolySprite
    {
        Texture = texture, Source = sprite.Source, Bounds = sprite.Bounds, Clip = sprite.Clip,
        Tint = Color.White, Nearest = 1,
    });
}
#endif
