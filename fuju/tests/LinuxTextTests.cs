#if TCODE_LINUX_TEXT_TESTS
using Fuju;
using Fuju.Graphics;
using Fuju.Typography;
using Fuju.Wgpu;

namespace Tcode.Tests;

[TestClass]
public sealed class LinuxTextTests
{
    [TestMethod]
    public void BundledGlyphUsesIndependentCoverageOnTheActualBackdrop()
    {
        using var backend = new Fuju.Linux.Typography.LinuxTextSystem();
        using var fonts = new LinuxTextSystem(backend);
        using var stream = typeof(Design).Assembly.GetManifestResourceStream("Tcode.Fonts.DMSans")!;
        using var bytes = new MemoryStream();
        stream.CopyTo(bytes);
        fonts.AddFont(bytes.ToArray());
        FontId face = fonts.ResolveFont(new FontDescriptor("DM Sans", 400));
        var line = new GlyphBuffer();
        fonts.ShapeRun("A", new ShapingRun(0, 1, face, 14, 0, "en"), line);
        var glyph = line.Glyphs[0];

        // Swash's native mask and the Fuju glyph atlas must be linked to the same upload.
        var mask = fonts.RasterizeGlyph(glyph.Font, glyph.Glyph, 14, 1, 0);
        Assert.IsTrue(mask.Width > 0 && mask.Height > 0);
        Assert.IsNull(fonts.TakeRgb(mask.Coverage.ToArray()));
        WgpuRenderer backendRenderer;
        try { backendRenderer = WgpuRenderer.CreateOffscreen(); }
        catch (NotSupportedException error) { Assert.Inconclusive(error.Message); return; }
        using var renderer = new LinuxTextRenderer(backendRenderer, fonts);
        if (!renderer.SupportsEffect(LinuxTextRenderer.Lcd)) { Assert.Inconclusive("The GPU has no shader effect support."); return; }
        var size = new PixelSize(mask.Width, mask.Height);
        var texture = renderer.CreateTexture(size, TextureFormat.Alpha8);
        try
        {
            renderer.UpdateTexture(texture, 0, 0, mask.Width, mask.Height, mask.Coverage);
            var bounds = new Rect(0, 0, size.Width, size.Height);
            var scene = new Scene();
            scene.Add(new MonoSprite { Texture = texture, Source = bounds, Bounds = bounds, Color = Color.Black });
            scene.Finish();
            var pixels = new byte[size.Width * size.Height * 4];
            renderer.RenderToPixels(scene, size, Color.White, pixels);
            int colored = 0;
            for (int i = 0; i < pixels.Length; i += 4)
            {
                if (Math.Abs(pixels[i] - pixels[i + 2]) > 20) colored++;
                Assert.AreEqual(255, pixels[i + 3]);
            }
            Assert.IsTrue(colored >= 6, $"Only {colored} pixels had distinct subpixel coverage.");

            var dark = new byte[pixels.Length];
            renderer.RenderToPixels(scene, size, Color.Black, dark);
            for (int i = 0; i < dark.Length; i += 4)
                Assert.IsTrue(dark[i] == 0 && dark[i + 1] == 0 && dark[i + 2] == 0);

            // Atlas eviction may reuse the same rectangle for an ordinary single-channel glyph.
            renderer.UpdateTexture(texture, 0, 0, mask.Width, mask.Height, new byte[mask.Width * mask.Height]);
            renderer.RenderToPixels(scene, size, Color.White, pixels);
            Assert.IsTrue(pixels.All(channel => channel == 255), "A reused monochrome slot still drew its previous glyph.");
        }
        finally { renderer.DestroyTexture(texture); }
    }
}
#endif
