#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
using Fuju;
using Fuju.Graphics;

namespace Tcode;

/// <summary>Composites RGB glyph masks through Fuju’s public renderer and backdrop effect.</summary>
internal sealed partial class LinuxTextRenderer(IRenderer inner, LinuxTextSystem fonts) : IRenderer
{
    public int MaxTextureSize => inner.MaxTextureSize;
    public bool SupportsMipmaps => inner.SupportsMipmaps;
    public NativeGraphicsDevice NativeDevice => inner.NativeDevice;
    public bool SupportsVideoTextures => inner.SupportsVideoTextures;
    public bool SupportsVideoHardwareBuffers => inner.SupportsVideoHardwareBuffers;
    public void Resize(PixelSize size) => inner.Resize(size);
    public bool SupportsExternalTexture(ExternalTextureKind kind) => inner.SupportsExternalTexture(kind);
    public TextureId ImportExternalTexture(in ExternalTextureDescriptor descriptor) => inner.ImportExternalTexture(in descriptor);
    public TextureId CreateVideoTexture(PixelSize size) => inner.CreateVideoTexture(size);
    public void UpdateVideoTexture(TextureId texture, ReadOnlySpan<byte> luma, int lumaStride, ReadOnlySpan<byte> chroma, int chromaStride, VideoColorimetry colorimetry) => inner.UpdateVideoTexture(texture, luma, lumaStride, chroma, chromaStride, colorimetry);
    public int UpdateVideoTexture(TextureId texture, nint hardwareBuffer, PixelRect visible, VideoColorimetry colorimetry) => inner.UpdateVideoTexture(texture, hardwareBuffer, visible, colorimetry);
    public void ReplaceExternalTexture(TextureId texture, in ExternalTextureDescriptor descriptor) => inner.ReplaceExternalTexture(texture, in descriptor);
    public bool SupportsEffect(EffectShader shader) => inner.SupportsEffect(shader);
    public void Dispose() => inner.Dispose();
}
#endif
