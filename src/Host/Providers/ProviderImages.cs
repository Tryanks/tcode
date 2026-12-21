using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal static partial class ProviderContent
{
    private static string? Sniff(ReadOnlySpan<byte> bytes) => bytes switch
    {
        [0x89, 0x50, 0x4e, 0x47, ..] => "image/png", [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [0x47, 0x49, 0x46, 0x38, ..] => "image/gif",
        [0x52, 0x49, 0x46, 0x46, _, _, _, _, 0x57, 0x45, 0x42, 0x50, ..] => "image/webp",
        _ => null
    };

    internal static JsonObject? ImageAttachment(string? data, string? declared, string? path = null)
    {
        if (string.IsNullOrEmpty(data)) return null;
        Span<byte> prefix = stackalloc byte[12];
        if (data.Length >= 16 && Convert.TryFromBase64Chars(data.AsSpan(0, 16), prefix, out var count))
            declared = Sniff(prefix[..count]) ?? declared;
        if (declared is null || !declared.StartsWith("image/", StringComparison.Ordinal)) return null;
        return new JsonObject { ["media_type"] = declared, ["data_base64"] = data, ["source_path"] = path };
    }

    private static JsonObject? ImageBlock(JsonObject block)
    {
        if (block.Text("type") == "image")
        {
            var source = block.Object("source") ?? block;
            return ImageAttachment(source.Text("data"), source.Text("mimeType") ?? source.Text("media_type"));
        }
        var uri = block.Text("type") switch
        {
            "input_image" => block.Text("image_url"), "inputImage" => block.Text("imageUrl"), "file" => block.Text("uri"),
            _ => null
        };
        if (uri is null || !uri.StartsWith("data:", StringComparison.Ordinal)) return null;
        int split = uri.IndexOf(";base64,", StringComparison.Ordinal);
        return split < 5 ? null : ImageAttachment(uri[(split + 8)..], uri[5..split]);
    }

    internal static async Task<JsonObject?> ImageAsync(string path, string? declared, CancellationToken cancel)
    {
        if (declared is not null && !declared.StartsWith("image/", StringComparison.Ordinal)) return null;
        try
        {
            var file = new FileInfo(path);
            if (!file.Exists || file.LinkTarget is not null || file.Length > 32 * 1024 * 1024) return null;
            var bytes = await File.ReadAllBytesAsync(file.FullName, cancel);
            return Sniff(bytes) is { } mime ? new JsonObject
            {
                ["media_type"] = mime, ["data_base64"] = Convert.ToBase64String(bytes)
            } : null;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { return null; }
    }
}
