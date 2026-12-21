using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;
using Meziantou.Framework.Imaging.Formats;

namespace Tcode.Host;

internal sealed partial class HostFiles
{
    private const int MaxImageBytes = 256 * 1024 * 1024;
    private const int MaxSide = 1024;
    private static readonly Lock CacheLock = new();
    private static readonly Lock[] GenerationLocks = Enumerable.Range(0, 64).Select(_ => new Lock()).ToArray();

    private static bool SupportedIcon(string extension) =>
        extension.ToLowerInvariant() is ".png" or ".jpg" or ".jpeg" or ".gif" or ".webp" or ".bmp" or ".tif" or ".tiff" or ".ico";

    private static string ConfiguredIcon(string root)
    {
        var file = Path.Combine(root, "tcode.json");
        string config;
        try { config = File.ReadAllText(file); }
        catch (FileNotFoundException) { config = File.ReadAllText(Path.Combine(root, "t3.json")); }
        var parsed = JsonNode.Parse(config) as JsonObject ?? throw new JsonException("Invalid project configuration.");
        if (parsed["iconPath"] is not JsonValue value || !value.TryGetValue<string>(out var path) || string.IsNullOrWhiteSpace(path))
            throw new IOException("The project has no valid iconPath.");
        return Path.GetFullPath(path, root);
    }

    internal static void ValidateIcon(byte[] data)
    {
        try
        {
            if (data.Length <= 128 * 1024 && Image.DetectFormat(data) == ImageFormat.Png)
            {
                var info = Image.Identify(data);
                if (info is { Width: >= 1 and <= 128, Height: >= 1 and <= 128, IsAnimated: false })
                {
                    using var image = Image.Load<Rgba32>(data);
                    return;
                }
            }
        }
        catch (ImageException ex) { throw new ProtocolException("invalid_icon", ex.Message); }
        throw new ProtocolException("invalid_icon", "Project icons must be PNGs of at most 128 × 128 pixels and 128 KiB.");
    }

    private static byte[] Thumbnail(string path, int pixels)
    {
        if (pixels is < 1 or > 128) throw new ProtocolException("invalid_icon", "Icon size must be between 1 and 128 pixels.");
        return Render(ReadBounded(path, MaxImageBytes), pixels, pixels, cover: false, icon: true);
    }

    internal static byte[] PreviewBytes(byte[] data, int width, int height, bool cover = true)
        => Render(data, width, height, cover, icon: false);

    private static byte[] Render(byte[] data, int width, int height, bool cover, bool icon)
    {
        if (width is < 1 or > MaxSide || height is < 1 or > MaxSide || data.Length > MaxImageBytes)
            throw new ProtocolException("invalid_preview", "The preview dimensions or image size are outside the supported range.");
        try
        {
            var info = Image.Identify(data);
            if (info.Format is not (ImageFormat.Png or ImageFormat.Jpeg or ImageFormat.Gif or ImageFormat.WebP
                or ImageFormat.Bmp or ImageFormat.Tiff or ImageFormat.Ico))
                throw new ProtocolException("invalid_preview", "Unsupported image type.");
            if ((long)info.Width * info.Height > 512L * 1024 * 1024 / 4)
                throw new ProtocolException("invalid_preview", "Image is too large to preview.");
            var turned = (int)info.Metadata.Orientation is >= 5 and <= 8;
            var (w, h) = turned ? (info.Height, info.Width) : (info.Width, info.Height);
            var horizontal = (double)width / w;
            var vertical = (double)height / h;
            var ratio = Math.Min(1, cover
                ? Math.Min(Math.Max(horizontal, vertical), (double)MaxSide / Math.Max(w, h))
                : Math.Min(horizontal, vertical));
            int Side(int v) => Math.Max(1, (int)Math.Round(v * ratio, MidpointRounding.AwayFromZero));
            var target = new Size(Side(info.Width), Side(info.Height));
            if (!icon && info.IsAnimated == false && info.Format is ImageFormat.Png or ImageFormat.Jpeg &&
                (int)info.Metadata.Orientation == 1 && ratio == 1 && data.Length <= NetworkLimit)
                return data;
            using var image = Image.Load<Rgba32>(data, new ImageDecodeOptions
            {
                FrameLimit = 1,
                TargetSize = target,
                Configuration = new ImageConfiguration
                {
                    Limits = new ImageResourceLimits { MaxLiveAllocationBytes = 512 * 1024 * 1024, MaxEncodedBytes = MaxImageBytes }
                },
                CmykConversion = new CmykConversionOptions(),
                Conversion = new PixelConversionOptions { DiscardIncompatibleColorProfile = true }
            });
            image.AutoOrient();
            if (image.Width != Side(w) || image.Height != Side(h))
                image.Resize(new ResizeOptions(Side(w), Side(h)) { Mode = ResizeMode.Stretch });
            using var output = new MemoryStream();
            if (icon || !image.IsOpaque())
                image.Frames[0].Save(output, new PngEncoder { MetadataHandling = MetadataHandling.Strip });
            else
                image.Frames[0].Save(output, new JpegEncoder { Quality = 80, MetadataHandling = MetadataHandling.Strip });
            return output.ToArray();
        }
        catch (ImageException ex) { throw new ProtocolException("invalid_preview", ex.Message); }
    }

    internal static byte[] CachedPreviewBytes(string dataDirectory, byte[] data, int width, int height)
    {
        if (data.Length > MaxImageBytes) throw new ProtocolException("invalid_preview", "Image is too large to preview.");
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        hash.AppendData("bytes\0"u8);
        hash.AppendData(data);
        return Cached(dataDirectory, hash, width, height, true, () => PreviewBytes(data, width, height));
    }

    private static byte[] CachedPreview(string path, int pixels, bool cover, string dataDirectory)
    {
        var info = new FileInfo(path);
        var size = info.Length;
        var modified = info.LastWriteTimeUtc;
        if (size > MaxImageBytes) throw new ProtocolException("invalid_preview", "Image is too large to preview.");
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        hash.AppendData("file\0"u8);
        hash.AppendData(Encoding.UTF8.GetBytes(path));
        Span<byte> identity = stackalloc byte[25];
        long ticks = (modified - DateTime.UnixEpoch).Ticks;
        BinaryPrimitives.WriteInt64LittleEndian(identity, size);
        identity[8] = ticks < 0 ? (byte)1 : (byte)0;
        BinaryPrimitives.WriteUInt128LittleEndian(identity[9..], (UInt128)Math.Abs(ticks) * 100);
        hash.AppendData(identity);
        return Cached(dataDirectory, hash, pixels, pixels, cover, () =>
        {
            var bytes = PreviewBytes(ReadBounded(path, MaxImageBytes), pixels, pixels, cover);
            info.Refresh();
            if (size != info.Length || info.LastWriteTimeUtc != modified)
                throw new ProtocolException("preview_changed", "Image changed while generating its preview.");
            return bytes;
        });
    }

    private static byte[] Cached(string dataDirectory, IncrementalHash hash, int width, int height, bool cover, Func<byte[]> generate)
    {
        if (width is < 1 or > MaxSide || height is < 1 or > MaxSide)
            throw new ProtocolException("invalid_preview", "The preview dimensions are outside the supported range.");
        Span<byte> target = stackalloc byte[9];
        BinaryPrimitives.WriteInt32LittleEndian(target, width);
        BinaryPrimitives.WriteInt32LittleEndian(target[4..], height);
        target[8] = cover ? (byte)2 : (byte)0;
        hash.AppendData(target);
        var key = hash.GetHashAndReset();
        lock (GenerationLocks[key[0] % GenerationLocks.Length])
            return LoadOrGenerate(dataDirectory, Convert.ToHexStringLower(key) + ".preview", generate);
    }

    private static byte[] LoadOrGenerate(string dataDirectory, string name, Func<byte[]> generate)
    {
        var cache = new DirectoryInfo(Path.Combine(dataDirectory, "image-previews-v1"));
        var cached = Path.Combine(cache.FullName, name);
        if (File.Exists(cached))
        {
            try { return ReadBounded(cached, MaxImageBytes); }
            catch (IOException) { }
        }
        var bytes = generate();
        try
        {
            lock (CacheLock)
            {
                cache.Create();
                var temp = Path.Combine(cache.FullName, $"{Guid.NewGuid():N}.tmp");
                try
                {
                    File.WriteAllBytes(temp, bytes);
                    File.Move(temp, cached, overwrite: true);
                }
                finally { File.Delete(temp); }
                var files = cache.GetFiles("*.preview").OrderBy(file => file.LastWriteTimeUtc).ToArray();
                var total = files.Sum(file => file.Length);
                for (var index = 0; index < files.Length && (total > 128 * 1024 * 1024 || files.Length - index > 2048); index++)
                {
                    total -= files[index].Length;
                    files[index].Delete();
                }
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"Cannot update the preview cache: {ex.Message}");
        }
        return bytes;
    }
}
