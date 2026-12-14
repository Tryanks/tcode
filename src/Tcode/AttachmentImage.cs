using Meziantou.Framework.Imaging;
using Meziantou.Framework.Imaging.Formats;

namespace Tcode;

internal sealed class MemoryAttachment(string name, byte[] bytes) : Fuju.FileItem(name, null)
{
    public override bool CanWrite => false;
    public override Task<Stream> OpenReadAsync(CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return Task.FromResult<Stream>(new MemoryStream(bytes, writable: false));
    }
    public override Task<Stream> OpenWriteAsync(CancellationToken cancellationToken = default) =>
        throw new NotSupportedException();
}

internal sealed record ImageResize(int OriginalWidth, int OriginalHeight, int Width, int Height)
{
    internal string Original => $"{OriginalWidth} × {OriginalHeight}";
    internal string Result => $"{Width} × {Height}";
}

internal sealed record AttachmentImage(string Name, byte[] Bytes, ImageResize? Scale)
{
    private const int MaxSide = 2048;

    internal static bool Matches(string name) => Path.GetExtension(name).ToLowerInvariant() is
        ".png" or ".jpg" or ".jpeg" or ".gif" or ".webp" or ".tif" or ".tiff" or ".bmp" or ".heic" or ".avif";

    internal static AttachmentImage Prepare(string name, byte[] data)
    {
        var info = Image.Identify(data);
        var format = info.Format;
        if (format == ImageFormat.Gif) return new(Path.ChangeExtension(name, ".gif"), data, null);
        var max = Math.Max(info.Width, info.Height);
        var ratio = Math.Min(1, (double)MaxSide / max);
        int Side(int side) => Math.Max(1, (int)Math.Round(side * ratio, MidpointRounding.AwayFromZero));
        using var frame = Image.Load<Rgba32>(data, new ImageDecodeOptions
        {
            FrameLimit = 1,
            TargetSize = new Size(Side(info.Width), Side(info.Height)),
            Configuration = new ImageConfiguration
            {
                Limits = new ImageResourceLimits
                {
                    MaxLiveAllocationBytes = 512L * 1024 * 1024,
                    MaxEncodedBytes = AttachmentUpload.MaximumBytes
                }
            },
            CmykConversion = new CmykConversionOptions(),
            Conversion = new PixelConversionOptions { DiscardIncompatibleColorProfile = true }
        });
        if (max <= MaxSide && format is ImageFormat.Png or ImageFormat.Jpeg or ImageFormat.WebP)
        {
            var extension = format switch { ImageFormat.Jpeg => ".jpg", ImageFormat.WebP => ".webp", _ => ".png" };
            return new(Path.ChangeExtension(name, extension), data, null);
        }
        frame.AutoOrient();
        var rotated = (int)info.Metadata.Orientation is >= 5 and <= 8;
        var (width, height) = rotated ? (info.Height, info.Width) : (info.Width, info.Height);
        var w = Side(width);
        var h = Side(height);
        if (frame.Width != w || frame.Height != h)
            frame.Resize(new ResizeOptions(w, h) { Mode = ResizeMode.Stretch });
        using var output = new MemoryStream();
        if (format == ImageFormat.Jpeg)
            frame.Frames[0].Save(output, new JpegEncoder { Quality = 85, MetadataHandling = MetadataHandling.Strip });
        else frame.Frames[0].Save(output, new PngEncoder { MetadataHandling = MetadataHandling.Strip });
        return new(Path.ChangeExtension(name, format == ImageFormat.Jpeg ? ".jpg" : ".png"), output.ToArray(),
            max <= MaxSide ? null : new ImageResize(width, height, w, h));
    }
}
